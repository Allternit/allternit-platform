import Foundation
import UIKit
@preconcurrency import UserNotifications
import os

// MARK: - Fixed identifiers (contract: docs api/system-surfaces.mdx)

/// Category identifiers the cloud puts in `aps.category`. Fixed: the server
/// and the app must agree on them.
enum NotificationCategoryID {
    static let approvalInline = "APPROVAL_INLINE"
    static let approvalReview = "APPROVAL_REVIEW"
    static let botReply = "BOT_REPLY"
    static let runDone = "RUN_DONE"
    static let needsFix = "NEEDS_FIX"
    /// An agent's message to its owner (`agent.message.sent`, send_user_message).
    static let agentMessage = "AGENT_MESSAGE"
    /// A Computers console alert (offline, cpu, disk): tap opens that computer.
    static let computerAlert = "COMPUTER_ALERT"
    /// An agent browser run wants a credential fill or a gated action approved.
    static let aciApproval = "ACI_APPROVAL"
    /// An agent browser run needs the owner (sign in, puzzle, secret).
    static let aciHuman = "ACI_HUMAN"
    /// ACI_HUMAN with an `ask_id`: the notification service extension renames
    /// the category so the button can read "Click when done".
    static let aciHumanAsk = "ACI_HUMAN_ASK"
    /// A site blocked the bot; Open shows the choices (continue / stop / re-run).
    static let aciBlocked = "ACI_BLOCKED"

    /// An AllternitOS kernel approval. Open only: the exact action is read in
    /// the app first, never approved from the lock screen.
    static let kernelApproval = "KERNEL_APPROVAL"

    /// A text an agent wants to send from the iPhone, or an app asking for
    /// Messages access (Native Bridge). Review and Deny only: a text is
    /// approved on its full review screen, never from a notification.
    static let textHold = "TEXT_HOLD"

    static let allACI: Set<String> = [aciApproval, aciHuman, aciHumanAsk, aciBlocked]

    /// MCP app events (platform #3645/#3661, contract C6). Event and watch
    /// banners are Open only; the approval banner has Approve (device auth)
    /// and Deny (destructive).
    static let mcpEvent = "MCP_EVENT"
    static let mcpEventApproval = "MCP_EVENT_APPROVAL"
    static let mcpWatch = "MCP_WATCH"

    /// Someone (a person or an agent) asks to control one of your computers
    /// (cloud-api `control_request` push kind, Control plan A3). Allow and
    /// Decline both need the phone unlocked; `data` carries `computer_id`
    /// and `handoff_id`.
    static let controlRequest = "CONTROL_REQUEST"
}

/// Button identifiers. Fixed, like the categories.
enum NotificationActionID: String, Sendable, CaseIterable {
    case approve = "APPROVE"
    case deny = "DENY"
    case reply = "REPLY"
    case review = "REVIEW"
    case open = "OPEN"
    case retry = "RETRY"
    case snooze = "SNOOZE"
    case continueRun = "CONTINUE"
    case stop = "STOP"
}

/// The one strings table for notification buttons and follow-up lines.
enum NotificationStrings {
    static let approve = String(localized: "Approve")
    static let deny = String(localized: "Deny")
    static let reply = String(localized: "Reply")
    static let review = String(localized: "Review")
    static let open = String(localized: "Open")
    static let retry = String(localized: "Retry")
    static let snooze = String(localized: "Snooze")
    static let continueRun = String(localized: "Continue")
    static let clickWhenDone = String(localized: "Click when done")
    static let stop = String(localized: "Stop")
    static let allow = String(localized: "Allow")
    static let decline = String(localized: "Decline")
    static let replyButton = String(localized: "Send")
    static let replyPlaceholder = String(localized: "Message the bot")
    static let replyAgentPlaceholder = String(localized: "Reply to your agent")

    static let changed = String(localized: "This changed. Review it again.")
    static let offline = String(localized: "Your computer is offline. Open Allternit to retry.")
    static let signedOut = String(localized: "Open Allternit to sign in, then try again.")
    static let failed = String(localized: "That didn't go through. Open Allternit to try again.")
    static let alreadyHandled = String(localized: "Already handled")
    static let reviewInApp = String(localized: "Open Allternit to review the exact text before it is sent.")
}

// MARK: - Categories

enum NotificationCategories {
    /// Every category, buttons in the contract's order. Buttons that act
    /// stay in the background (`.authenticationRequired`, never
    /// `.foreground`); Review and Open bring the app up.
    static func all() -> Set<UNNotificationCategory> {
        let auth: UNNotificationActionOptions = [.authenticationRequired]
        func button(_ id: NotificationActionID, _ title: String, _ options: UNNotificationActionOptions) -> UNNotificationAction {
            UNNotificationAction(identifier: id.rawValue, title: title, options: options)
        }
        func reply(_ placeholder: String = NotificationStrings.replyPlaceholder) -> UNTextInputNotificationAction {
            UNTextInputNotificationAction(
                identifier: NotificationActionID.reply.rawValue,
                title: NotificationStrings.reply,
                options: auth,
                textInputButtonTitle: NotificationStrings.replyButton,
                textInputPlaceholder: placeholder
            )
        }
        let approve = button(.approve, NotificationStrings.approve, auth)
        let deny = button(.deny, NotificationStrings.deny, [.authenticationRequired, .destructive])
        let review = button(.review, NotificationStrings.review, [.foreground])
        let open = button(.open, NotificationStrings.open, [.foreground])
        return [
            UNNotificationCategory(identifier: NotificationCategoryID.approvalInline,
                                   actions: [approve, deny, reply()], intentIdentifiers: []),
            UNNotificationCategory(identifier: NotificationCategoryID.approvalReview,
                                   actions: [review, deny, reply()], intentIdentifiers: []),
            UNNotificationCategory(identifier: NotificationCategoryID.botReply,
                                   actions: [reply(), open], intentIdentifiers: []),
            UNNotificationCategory(identifier: NotificationCategoryID.runDone,
                                   actions: [open], intentIdentifiers: []),
            // Reply posts into the agent's session (any session, bot or not);
            // Open (and a plain tap) opens its thread or chat.
            UNNotificationCategory(identifier: NotificationCategoryID.agentMessage,
                                   actions: [reply(NotificationStrings.replyAgentPlaceholder), open], intentIdentifiers: []),
            UNNotificationCategory(identifier: NotificationCategoryID.computerAlert,
                                   actions: [open], intentIdentifiers: []),
            // Agent browser. Approve needs the phone unlocked (Face ID or the
            // passcode); Deny and Stop also work from the lock screen.
            UNNotificationCategory(identifier: NotificationCategoryID.aciApproval,
                                   actions: [approve, button(.deny, NotificationStrings.deny, [.destructive])],
                                   intentIdentifiers: []),
            UNNotificationCategory(identifier: NotificationCategoryID.aciHuman,
                                   actions: [button(.continueRun, NotificationStrings.continueRun, auth),
                                             button(.stop, NotificationStrings.stop, [.destructive])],
                                   intentIdentifiers: []),
            UNNotificationCategory(identifier: NotificationCategoryID.aciHumanAsk,
                                   actions: [button(.continueRun, NotificationStrings.clickWhenDone, auth),
                                             button(.stop, NotificationStrings.stop, [.destructive])],
                                   intentIdentifiers: []),
            UNNotificationCategory(identifier: NotificationCategoryID.aciBlocked,
                                   actions: [open], intentIdentifiers: []),
            UNNotificationCategory(identifier: NotificationCategoryID.kernelApproval,
                                   actions: [open], intentIdentifiers: []),
            // MCP app events. Approve needs the phone unlocked; Deny also works
            // from the lock screen. Event and watch banners only open the app.
            UNNotificationCategory(identifier: NotificationCategoryID.mcpEvent,
                                   actions: [open], intentIdentifiers: []),
            UNNotificationCategory(identifier: NotificationCategoryID.mcpEventApproval,
                                   actions: [approve, button(.deny, NotificationStrings.deny, [.destructive])],
                                   intentIdentifiers: []),
            UNNotificationCategory(identifier: NotificationCategoryID.mcpWatch,
                                   actions: [open], intentIdentifiers: []),
            // Control asks: Allow and Decline both ask for Face ID / the passcode first.
            UNNotificationCategory(identifier: NotificationCategoryID.controlRequest,
                                   actions: [button(.approve, NotificationStrings.allow, auth),
                                             button(.deny, NotificationStrings.decline, [.authenticationRequired, .destructive])],
                                   intentIdentifiers: []),
            UNNotificationCategory(identifier: NotificationCategoryID.textHold,
                                   actions: [review, deny], intentIdentifiers: []),
            UNNotificationCategory(identifier: NotificationCategoryID.needsFix,
                                   actions: [button(.retry, NotificationStrings.retry, auth),
                                             button(.snooze, NotificationStrings.snooze, auth)],
                                   intentIdentifiers: []),
        ]
    }

    static func register() {
        UNUserNotificationCenter.current().setNotificationCategories(all())
    }
}

// MARK: - Resolver

/// Answers an inbox item without UI: notification buttons today, Live
/// Activity buttons (I3) and App Intents (I4c) later.
///
/// - Targets the item's own computer (`runtimeId` from the push) through the
///   cloud relay, else the active one.
/// - Approve carries `contentHash`; the runtime answers 409 `changed` when
///   the item moved on. Deny, Retry and Snooze use the same inbox routes as
///   the Inbox sheet. Reply posts the owner's text to the bot's session; it
///   never sends anything to another person (that only happens on Approve).
/// - Credentials come without UI (see `BackgroundCredential`).
enum NotificationActions {
    static let log = Logger(subsystem: "com.allternit.mobile", category: "notification-actions")

    /// What the action turned out to be.
    enum Result: Equatable, Sendable {
        case done
        /// 404: someone (another device, the bot) already handled it.
        case alreadyHandled
        /// 409 `changed`: the text or recipient changed since the push.
        case changed
        /// The computer is offline, asleep past the wait, or not paired.
        case offline
        /// No credential worked (401/403, or none available).
        case signedOut
        case failed(String)
        /// The answer did not end as asked; `closed` = the item is not offered again.
        case refused(String, closed: Bool)
        /// The action does not apply (no inbox id, no session, empty reply).
        case invalid
    }

    /// The request an action turns into.
    enum Operation: Equatable, Sendable {
        case approve(contentHash: String?)
        case deny
        case reply(sessionId: String, text: String)
        case retry
        case snooze(minutes: Int)

        var maySend: Bool {
            switch self {
            case .approve, .retry: return true
            case .deny, .reply, .snooze: return false
            }
        }
    }

    /// What to do with the notification afterwards.
    enum FollowUp: Equatable, Sendable {
        /// Remove the delivered notification(s) for the item.
        case remove
        /// Remove the stale one and post a local notification with sound.
        case replace(String)
        /// Keep the original (its buttons can be tried again) and post a
        /// local notification with sound.
        case notify(String)
        case none
    }

    // MARK: Pure mapping (tested)

    static func operation(for action: NotificationActionID, contentHash: String?,
                          sessionId: String?, replyText: String?) -> Operation? {
        switch action {
        case .approve: return .approve(contentHash: contentHash?.nilIfBlank)
        case .deny: return .deny
        case .retry: return .retry
        case .snooze: return .snooze(minutes: 60)
        case .reply:
            guard let sessionId = sessionId?.nilIfBlank,
                  let text = replyText?.trimmingCharacters(in: .whitespacesAndNewlines).nilIfBlank else { return nil }
            return .reply(sessionId: sessionId, text: text)
        case .review, .open, .continueRun, .stop: return nil
        }
    }

    /// Approve from a notification is refused for review-only items: text
    /// holds (`subkind: "text_send"`), Messages access requests, any push in
    /// the TEXT_HOLD category and any push not marked `approveInline: true`
    /// (missing means no), even when the server sent them under a category
    /// with an Approve button. Pure, tested.
    static func approveAllowed(category: String, data: [String: Any]) -> Bool {
        if category == NotificationCategoryID.textHold { return false }
        let subkind = data["subkind"] as? String
        let kind = data["kind"] as? String
        if subkind == "text_send" || subkind == "messages_access" || kind == "text_send" || kind == "messages_access" {
            return false
        }
        return data["approveInline"] as? Bool == true
    }

    // MARK: Agent browser buttons (ACI_APPROVAL / ACI_HUMAN)

    /// What an agent browser button does. Pure, so it is tested.
    enum ACIOperation: Equatable, Sendable {
        case approve(approvalId: String)
        case deny(approvalId: String)
        case humanDone(computerId: String)
        case askDone(computerId: String, askId: String)
        case stop(runId: String)
    }

    /// The call a button turns into, from the push's `data` (snake_case keys
    /// from cloud-api; camelCase is read too). nil when the ids it needs are
    /// missing or the button does not belong to the category.
    static func aciOperation(category: String, action: NotificationActionID, data: [String: Any]) -> ACIOperation? {
        func value(_ snake: String, _ camel: String) -> String? {
            ((data[snake] as? String) ?? (data[camel] as? String))?.nilIfBlank
        }
        switch (category, action) {
        case (NotificationCategoryID.aciApproval, .approve):
            return value("approval_id", "approvalId").map { .approve(approvalId: $0) }
        case (NotificationCategoryID.aciApproval, .deny):
            return value("approval_id", "approvalId").map { .deny(approvalId: $0) }
        case (NotificationCategoryID.aciHuman, .continueRun), (NotificationCategoryID.aciHumanAsk, .continueRun):
            guard let computer = value("computer_id", "computerId") else { return nil }
            if let askId = value("ask_id", "askId") { return .askDone(computerId: computer, askId: askId) }
            return .humanDone(computerId: computer)
        case (NotificationCategoryID.aciHuman, .stop), (NotificationCategoryID.aciHumanAsk, .stop):
            return value("run_id", "runId").map { .stop(runId: $0) }
        default:
            return nil
        }
    }

    /// Runs an agent browser button against the push's own computer, with the
    /// background credential (no UI).
    static func resolveACI(category: String, action: NotificationActionID, data: [String: Any]) async -> Result {
        guard let op = aciOperation(category: category, action: action, data: data) else { return .invalid }
        let credential = await BackgroundCredential.current()
        guard let token = credential.token else { return .signedOut }
        // "Done" on an ask needs the person's own session as proof. The device
        // token is not one, so the follow-up opens the app instead.
        if case .askDone = op, credential.kind != .clerk { return .signedOut }
        let runtime = ((data["computer_id"] as? String) ?? (data["computerId"] as? String))?.nilIfBlank
        let client = ACIAgentClient()
        do {
            try await withTimeout(seconds: 25) {
                switch op {
                case .approve(let id): try await client.approveHandoff(approvalId: id, runtimeId: runtime, bearer: token)
                case .deny(let id): try await client.denyHandoff(approvalId: id, runtimeId: runtime, bearer: token)
                case .humanDone(let computer): try await client.humanDone(computerId: computer, runtimeId: runtime, bearer: token)
                case .askDone(let computer, let askId):
                    try await client.answerHumanAsk(computerId: computer, askId: askId, action: "done", runtimeId: runtime, bearer: token)
                case .stop(let run): try await client.stopRun(runId: run, runtimeId: runtime, bearer: token)
                }
            }
            return .done
        } catch {
            // 409 on an ask: it closed (or was replaced) before the tap.
            if case .askDone = op, case APIError.httpError(409, _) = error { return .alreadyHandled }
            return classify(error)
        }
    }

    // MARK: MCP event approval (MCP_EVENT_APPROVAL)

    /// The call an MCP event approval button turns into. Pure, so it is tested.
    struct MCPEventRunCall: Equatable, Sendable {
        let connector: String
        let subscriptionId: String
        let runId: String
        /// `approve` or `deny`, the last path segment of `runs/:jid/:action`.
        let verb: String
    }

    /// From the push's `data` (snake_case; camelCase is read too). nil when
    /// the button does not belong to the category or an id is missing.
    /// `subscription_id` is the events subscription the run belongs to: the
    /// route path needs it (`/connectors/:id/events/subscriptions/:sid/runs/:jid/:action`).
    static func mcpEventRunCall(category: String, action: NotificationActionID, data: [String: Any]) -> MCPEventRunCall? {
        func value(_ snake: String, _ camel: String) -> String? {
            ((data[snake] as? String) ?? (data[camel] as? String))?.nilIfBlank
        }
        guard category == NotificationCategoryID.mcpEventApproval, action == .approve || action == .deny,
              let run = value("run_id", "runId"),
              let connector = value("connector", "connectorId"),
              let sid = value("subscription_id", "subscriptionId") else { return nil }
        return MCPEventRunCall(connector: connector, subscriptionId: sid, runId: run,
                               verb: action == .approve ? "approve" : "deny")
    }

    /// Runs an MCP event approval button against the push's own computer.
    static func resolveMCPEvent(category: String, action: NotificationActionID, data: [String: Any]) async -> Result {
        guard let call = mcpEventRunCall(category: category, action: action, data: data) else { return .invalid }
        let credential = await BackgroundCredential.current()
        guard let token = credential.token else { return .signedOut }
        let runtime = ((data["runtime_id"] as? String) ?? (data["runtimeId"] as? String))?.nilIfBlank
        do {
            try await withTimeout(seconds: 25) {
                try await McpServersClient.shared.actOnEventRun(
                    connector: call.connector, subscriptionId: call.subscriptionId, runId: call.runId,
                    verb: call.verb, runtimeId: runtime, bearer: token)
            }
            return .done
        } catch {
            return classify(error)
        }
    }

    // MARK: Control request (CONTROL_REQUEST)

    /// The answer a Control button turns into, from the push's `data`
    /// (snake_case; camelCase is read too). nil when an id is missing or the
    /// button does not belong to the category.
    struct ControlAnswer: Equatable, Sendable {
        let computerId: String
        let handoffId: String
        let allow: Bool
    }

    static func controlAnswer(category: String, action: NotificationActionID, data: [String: Any]) -> ControlAnswer? {
        func value(_ keys: String...) -> String? {
            for k in keys { if let v = (data[k] as? String)?.nilIfBlank { return v } }
            return nil
        }
        guard category == NotificationCategoryID.controlRequest, action == .approve || action == .deny,
              let computer = value("computer_id", "computerId"),
              let handoff = value("handoff_id", "handoffId", "request_id", "requestId") else { return nil }
        return ControlAnswer(computerId: computer, handoffId: handoff, allow: action == .approve)
    }

    /// Allow or Decline from the notification, through the Control routes.
    static func resolveControl(category: String, action: NotificationActionID, data: [String: Any]) async -> Result {
        guard let answer = controlAnswer(category: category, action: action, data: data) else { return .invalid }
        // Waits up to 2 s for the Clerk session the APIClient signs with.
        guard await BackgroundCredential.current().token != nil else { return .signedOut }
        do {
            try await withTimeout(seconds: 25) {
                if answer.allow {
                    _ = try await ControlClient.shared.accept(computerId: answer.computerId, handoffId: answer.handoffId)
                } else {
                    _ = try await ControlClient.shared.decline(computerId: answer.computerId, handoffId: answer.handoffId)
                }
            }
            return .done
        } catch let failure as ControlClient.Failure {
            switch failure {
            // A handoff that is gone (answered elsewhere or expired) answers 404.
            case .notLive: return .alreadyHandled
            case .noComputer: return .offline
            case .signedOut: return .signedOut
            case .forbidden, .server, .chooseHost: return .failed(failure.errorDescription ?? "")
            }
        } catch {
            return classify(error)
        }
    }

    static func classify(_ error: Error) -> Result {
        switch error {
        case let problem as SendProblem: return .refused(problem.message, closed: problem.isClosed)
        case APIError.httpError(let status, _):
            switch status {
            case 404: return .alreadyHandled
            case 409: return .changed
            case 401, 403: return .signedOut
            case 502, 503, 504: return .offline
            default: return .failed("HTTP \(status)")
            }
        case RuntimeRelayError.noComputer, RuntimeRelayError.unreachable: return .offline
        case is NotificationActionTimeout: return .offline
        case is URLError: return .offline
        case is CancellationError: return .offline
        default: return .failed(error.localizedDescription)
        }
    }

    static func followUp(for result: Result) -> FollowUp {
        switch result {
        case .done, .alreadyHandled: return .remove
        case .changed: return .replace(NotificationStrings.changed)
        case .offline: return .notify(NotificationStrings.offline)
        case .signedOut: return .notify(NotificationStrings.signedOut)
        case .failed: return .notify(NotificationStrings.failed)
        case .refused(let message, let closed): return closed ? .replace(message) : .notify(message)
        case .invalid: return .none
        }
    }

    // MARK: Public entry

    /// Resolves one inbox item. Callable from any surface without UI.
    /// Never throws; finishes within ~25 s (the relay's wake wait is cut
    /// short so the system's background time is not exceeded).
    static func resolve(inboxId: String, action: NotificationActionID, contentHash: String?,
                        runtimeId: String?, sessionId: String?, replyText: String?) async -> Result {
        guard let operation = operation(for: action, contentHash: contentHash,
                                        sessionId: sessionId, replyText: replyText) else { return .invalid }
        if case .reply = operation {} else if inboxId.isEmpty { return .invalid }
        let started = ContinuousClock.now
        let credential = await BackgroundCredential.current()
        log.notice("action \(action.rawValue, privacy: .public) credential=\(credential.kind.rawValue, privacy: .public) runtime=\(runtimeId ?? "active", privacy: .public)")
        guard let token = credential.token else {
            log.notice("action \(action.rawValue, privacy: .public) no credential")
            return .signedOut
        }
        let result: Result
        do {
            try await withTimeout(seconds: 25) {
                try await perform(operation, inboxId: inboxId, runtimeId: runtimeId?.nilIfBlank, bearer: token)
            }
            result = .done
        } catch {
            // Out of time while an approve or resend was on its way: nobody knows whether it went out.
            result = classify(SendProblem.lost(error, maySend: operation.maySend))
        }
        let elapsed = ContinuousClock.now - started
        log.notice("action \(action.rawValue, privacy: .public) result=\(String(describing: result), privacy: .public) credential=\(credential.kind.rawValue, privacy: .public) elapsed_ms=\(elapsed.milliseconds, privacy: .public)")
        if case .done = result {
            // The widget's counts changed (approve, deny, snooze, retry).
            Task { @MainActor in await StatusSnapshotWriter.refreshFromCloud() }
        }
        return result
    }

    private static func perform(_ op: Operation, inboxId: String, runtimeId: String?, bearer: String) async throws {
        let inbox = InboxClient.shared
        switch op {
        case .approve(let hash):
            var body: [String: Any] = ["surface": "notification"]
            if let hash { body["contentHash"] = hash }
            try await inbox.act(inboxId, verb: "approve", body: body, runtimeId: runtimeId, bearer: bearer)
        case .deny:
            try await inbox.act(inboxId, verb: "approve", body: ["decision": "deny", "surface": "notification"],
                                runtimeId: runtimeId, bearer: bearer)
        case .retry:
            try await inbox.act(inboxId, verb: "retry", runtimeId: runtimeId, bearer: bearer)
        case .snooze(let minutes):
            try await inbox.act(inboxId, verb: "snooze", body: ["minutes": minutes], runtimeId: runtimeId, bearer: bearer)
        case .reply(let sessionId, let text):
            try await BotModeClient.shared.sendUserMessage(sessionId: sessionId, text: text)
        }
    }

    // MARK: Notification response (AppDelegate)

    /// Handles a button press. Runs under a background task assertion and
    /// returns on every path (the async delegate method then completes).
    static func handle(response: UNNotificationResponse) async {
        let request = response.notification.request
        let userInfo = request.content.userInfo
        let data = userInfo["data"] as? [String: Any] ?? [:]
        guard let action = NotificationActionID(rawValue: response.actionIdentifier) else { return }
        // Agent browser pushes carry their own ids, not an inbox item.
        let category = request.content.categoryIdentifier
        if NotificationCategoryID.allACI.contains(category) {
            let assertion = await BackgroundAssertion.begin(name: "notification-\(action.rawValue)")
            defer { Task { await assertion.end() } }
            let result = await resolveACI(category: category, action: action, data: data)
            await apply(followUp(for: result), request: request, inboxId: "", userInfo: userInfo)
            return
        }
        if category == NotificationCategoryID.controlRequest {
            let assertion = await BackgroundAssertion.begin(name: "notification-\(action.rawValue)")
            defer { Task { await assertion.end() } }
            let result = await resolveControl(category: category, action: action, data: data)
            await apply(followUp(for: result), request: request, inboxId: "", userInfo: userInfo)
            return
        }
        if category == NotificationCategoryID.mcpEventApproval {
            let assertion = await BackgroundAssertion.begin(name: "notification-\(action.rawValue)")
            defer { Task { await assertion.end() } }
            let result = await resolveMCPEvent(category: category, action: action, data: data)
            await apply(followUp(for: result), request: request, inboxId: "", userInfo: userInfo)
            return
        }
        let inboxId = data["inboxId"] as? String ?? ""
        let reply = (response as? UNTextInputNotificationResponse)?.userText
        if action == .approve, !approveAllowed(category: category, data: data) {
            await apply(.notify(NotificationStrings.reviewInApp), request: request, inboxId: inboxId, userInfo: userInfo)
            return
        }

        let assertion = await BackgroundAssertion.begin(name: "notification-\(action.rawValue)")
        defer { Task { await assertion.end() } }

        let result = await resolve(
            inboxId: inboxId, action: action,
            contentHash: data["contentHash"] as? String,
            runtimeId: data["runtimeId"] as? String,
            sessionId: (data["sessionId"] as? String) ?? (data["threadSessionId"] as? String),
            replyText: reply
        )
        await apply(followUp(for: result), request: request, inboxId: inboxId, userInfo: userInfo)
        if result == .done || result == .alreadyHandled {
            await MainActor.run { InboxStore.shared.removeLocally(inboxId) }
        }
    }

    private static func apply(_ followUp: FollowUp, request: UNNotificationRequest,
                              inboxId: String, userInfo: [AnyHashable: Any]) async {
        let center = UNUserNotificationCenter.current()
        switch followUp {
        case .none:
            return
        case .remove:
            center.removeDeliveredNotifications(withIdentifiers: [request.identifier])
            if !inboxId.isEmpty { await removeDelivered(inboxIds: [inboxId], tags: []) }
        case .replace(let line):
            center.removeDeliveredNotifications(withIdentifiers: [request.identifier])
            await postFollowUp(line, title: request.content.title, inboxId: inboxId, userInfo: userInfo)
        case .notify(let line):
            await postFollowUp(line, title: request.content.title, inboxId: inboxId, userInfo: userInfo)
        }
    }

    /// A local notification with sound that opens the item when tapped.
    private static func postFollowUp(_ line: String, title: String, inboxId: String, userInfo: [AnyHashable: Any]) async {
        let content = UNMutableNotificationContent()
        content.title = title.isEmpty ? "Allternit" : title
        content.body = line
        content.sound = .default
        var info: [String: Any] = [:]
        if let data = userInfo["data"] as? [String: Any] { info["data"] = data }
        if let url = userInfo["url"] as? String { info["url"] = url }
        content.userInfo = info
        let id = "followup-" + (inboxId.isEmpty ? UUID().uuidString : inboxId)
        try? await UNUserNotificationCenter.current().add(
            UNNotificationRequest(identifier: id, content: content, trigger: nil)
        )
    }

    // MARK: Revoke + reconcile

    /// A delivered notification belongs to an item when its request id (the
    /// `apns-collapse-id` when the server set one, else a system id), its
    /// thread id, its `tag`, or its `data.inboxId` matches.
    static func matches(identifier: String, threadId: String, userInfo: [AnyHashable: Any],
                        inboxIds: Set<String>, tags: Set<String>) -> Bool {
        let data = userInfo["data"] as? [String: Any]
        let inboxId = data?["inboxId"] as? String
        let tag = userInfo["tag"] as? String
        if let inboxId, inboxIds.contains(inboxId) || tags.contains(tagFor(inboxId: inboxId)) { return true }
        if tags.contains(identifier) || (!threadId.isEmpty && tags.contains(threadId)) { return true }
        if let tag, tags.contains(tag) { return true }
        if identifier.hasPrefix("followup-"), inboxIds.contains(String(identifier.dropFirst("followup-".count))) { return true }
        return false
    }

    /// `approval:ap1` → `approval-ap1`, the cloud's tag for an inbox item.
    static func tagFor(inboxId: String) -> String {
        inboxId.replacingOccurrences(of: ":", with: "-")
    }

    static func removeDelivered(inboxIds: Set<String>, tags: Set<String>) async {
        guard !inboxIds.isEmpty || !tags.isEmpty else { return }
        let center = UNUserNotificationCenter.current()
        let delivered = await center.deliveredNotifications()
        let ids = delivered.compactMap { note -> String? in
            let r = note.request
            return matches(identifier: r.identifier, threadId: r.content.threadIdentifier,
                           userInfo: r.content.userInfo, inboxIds: inboxIds, tags: tags) ? r.identifier : nil
        }
        if !ids.isEmpty {
            center.removeDeliveredNotifications(withIdentifiers: ids)
            log.notice("removed \(ids.count, privacy: .public) delivered notification(s)")
        }
    }

    /// Background push `{"data":{"event":"notification.revoke","tags":[…]}}`.
    /// Returns false when the payload is not a revoke.
    static func revokeTargets(userInfo: [AnyHashable: Any]) -> (inboxIds: Set<String>, tags: Set<String>)? {
        guard let data = userInfo["data"] as? [String: Any],
              data["event"] as? String == "notification.revoke" else { return nil }
        return (Set(data["inboxIds"] as? [String] ?? []), Set(data["tags"] as? [String] ?? []))
    }

    /// On every foreground: drop delivered notifications whose inbox item is
    /// gone. Only runs when the inbox list loaded (an offline computer
    /// removes nothing).
    @MainActor
    static func reconcileDelivered() async {
        let store = InboxStore.shared
        await store.refresh()
        guard store.hasLoaded, store.isAvailable, store.error == nil else { return }
        let live = Set(store.items.map(\.id))
        let delivered = await UNUserNotificationCenter.current().deliveredNotifications()
        var gone: Set<String> = []
        for note in delivered {
            let data = note.request.content.userInfo["data"] as? [String: Any]
            if let id = data?["inboxId"] as? String, !id.isEmpty, !live.contains(id) { gone.insert(id) }
        }
        await removeDelivered(inboxIds: gone, tags: [])
    }
}

// MARK: - Credentials without UI

/// The Bearer a background action uses, chosen without showing anything.
///
/// The phone may have launched the app in the background (after the unlock
/// that `.authenticationRequired` asks for). Clerk restores its session from
/// its own keychain asynchronously, so it is given up to 2 s to appear. When
/// it has not loaded, the runtime device token (`allternit_runtime_…`) is
/// used. Cloud-api's relay accepts that token only once the relay route
/// takes device credentials; until then it answers 401, which shows as
/// "Open Allternit to sign in" (see the os_log line with `credential=`).
enum BackgroundCredential {
    enum Kind: String, Sendable { case clerk, device, none }

    struct Value: Sendable {
        let token: String?
        let kind: Kind
    }

    @MainActor
    static func current(clerkWait: Duration = .seconds(2)) async -> Value {
        let deadline = ContinuousClock.now + clerkWait
        repeat {
            // getToken() returns nil at once while Clerk has no session.
            if let token = try? await AuthManager.shared.getToken(), !token.isEmpty {
                return Value(token: token, kind: .clerk)
            }
            try? await Task.sleep(for: .milliseconds(200))
            AuthManager.shared.refreshAuthState()
        } while ContinuousClock.now < deadline
        if let device = RuntimePairing.shared.deviceToken() { return Value(token: device, kind: .device) }
        return Value(token: nil, kind: .none)
    }
}

// MARK: - Helpers

struct NotificationActionTimeout: Error {}

/// Runs `body`, throwing `NotificationActionTimeout` after `seconds`.
func withTimeout(seconds: Double, _ body: @escaping @Sendable () async throws -> Void) async throws {
    try await withThrowingTaskGroup(of: Void.self) { group in
        group.addTask { try await body() }
        group.addTask {
            try await Task.sleep(for: .seconds(seconds))
            throw NotificationActionTimeout()
        }
        defer { group.cancelAll() }
        try await group.next()
    }
}

/// A `beginBackgroundTask` assertion so the process is not suspended while
/// an action's request is in flight.
@MainActor
final class BackgroundAssertion {
    private var id: UIBackgroundTaskIdentifier = .invalid

    static func begin(name: String) -> BackgroundAssertion {
        let a = BackgroundAssertion()
        a.id = UIApplication.shared.beginBackgroundTask(withName: name) { [weak a] in a?.end() }
        return a
    }

    func end() {
        guard id != .invalid else { return }
        UIApplication.shared.endBackgroundTask(id)
        id = .invalid
    }
}

private extension String {
    var nilIfBlank: String? {
        trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : self
    }
}

private extension Duration {
    var milliseconds: Int64 {
        let c = components
        return c.seconds * 1000 + c.attoseconds / 1_000_000_000_000_000
    }
}
