import XCTest
import UserNotifications
@testable import Allternit

/// The button → request mapping and what each answer does to the
/// notification (plan step I1).
final class NotificationActionsTests: XCTestCase {
    func testApproveCarriesTheContentHash() {
        XCTAssertEqual(
            NotificationActions.operation(for: .approve, contentHash: "ab12", sessionId: nil, replyText: nil),
            .approve(contentHash: "ab12")
        )
        XCTAssertEqual(
            NotificationActions.operation(for: .approve, contentHash: "  ", sessionId: nil, replyText: nil),
            .approve(contentHash: nil)
        )
    }

    func testReplyNeedsSessionAndText() {
        XCTAssertEqual(
            NotificationActions.operation(for: .reply, contentHash: nil, sessionId: "s1", replyText: " hi "),
            .reply(sessionId: "s1", text: "hi")
        )
        XCTAssertNil(NotificationActions.operation(for: .reply, contentHash: nil, sessionId: nil, replyText: "hi"))
        XCTAssertNil(NotificationActions.operation(for: .reply, contentHash: nil, sessionId: "s1", replyText: "   "))
    }

    func testOpenAndReviewAreNotBackgroundOperations() {
        XCTAssertNil(NotificationActions.operation(for: .open, contentHash: nil, sessionId: nil, replyText: nil))
        XCTAssertNil(NotificationActions.operation(for: .review, contentHash: nil, sessionId: nil, replyText: nil))
    }

    func test404IsSilentRemoval() {
        let result = NotificationActions.classify(APIError.httpError(statusCode: 404, message: nil))
        XCTAssertEqual(result, .alreadyHandled)
        XCTAssertEqual(NotificationActions.followUp(for: result), .remove)
    }

    func test409ChangedReplacesWithALocalNotification() {
        let result = NotificationActions.classify(APIError.httpError(statusCode: 409, message: "changed"))
        XCTAssertEqual(result, .changed)
        XCTAssertEqual(NotificationActions.followUp(for: result), .replace("This changed. Review it again."))
    }

    func testOfflineComputerKeepsTheOriginalAndTellsTheOwner() {
        for error: Error in [RuntimeRelayError.unreachable, RuntimeRelayError.noComputer, NotificationActionTimeout(), URLError(.notConnectedToInternet)] {
            let result = NotificationActions.classify(error)
            XCTAssertEqual(result, .offline, "\(error)")
            XCTAssertEqual(NotificationActions.followUp(for: result), .notify("Your computer is offline. Open Allternit to retry."))
        }
    }

    func testAuthFailureTellsTheOwnerToOpenTheApp() {
        let result = NotificationActions.classify(APIError.httpError(statusCode: 401, message: nil))
        XCTAssertEqual(result, .signedOut)
        if case .notify = NotificationActions.followUp(for: result) {} else { XCTFail("expected a local notification") }
    }

    // MARK: What a send came to

    private func problem(_ status: Int, _ json: String = "", approve: Bool = true) -> SendProblem? {
        SendProblem.read(status: status, data: Data(json.utf8), approve: approve)
    }

    func testOnlyASentOrSilent200IsApproved() {
        XCTAssertNil(problem(200, #"{"id":"approval:a","result":{"state":"approved","send":{"state":"sent"}}}"#))
        XCTAssertNil(problem(200, #"{"id":"approval:a","result":{"state":"approved"}}"#))
        XCTAssertNil(problem(200, #"{"decided":true,"email":{"actioned":true,"status":"sent"}}"#))
        // An older computer says 200 for a send that failed.
        XCTAssertEqual(problem(200, #"{"result":{"send":{"state":"channel_offline"}}}"#), .notSent("Not sent. The channel did not take it."))
        XCTAssertEqual(problem(200, #"{"result":{"send":{"state":"unconfirmed"}}}"#), .unconfirmed(SendProblem.unclear))
        XCTAssertEqual(problem(200, #"{"decided":true,"email":{"actioned":false,"error":"x"}}"#), .notSent("Not sent. The mail service did not take it."))
    }

    func testRefusalsKeepTheComputersMessage() {
        XCTAssertEqual(problem(502, #"{"error":"send_failed","code":"SEND_FAILED","message":"Not sent. Slack is offline.","waiting":true}"#), .notSent("Not sent. Slack is offline."))
        XCTAssertEqual(problem(502, #"{"error":"send_unconfirmed","code":"SEND_UNCONFIRMED","message":"This may have gone out."}"#), .unconfirmed("This may have gone out."))
        XCTAssertEqual(problem(409, #"{"error":"already_decided","code":"ALREADY_DECIDED","message":"This email was already sent."}"#, approve: false), .decided("This email was already sent."))
        XCTAssertEqual(problem(403, #"{"error":"person_required","code":"PERSON_REQUIRED","message":"Only you can approve this."}"#), .personOnly("Only you can approve this."))
        XCTAssertEqual(problem(403, #"{"error":"An agent can't approve this.","code":"FORBIDDEN_CALLER"}"#), .personOnly("An agent can't approve this."))
    }

    func testA502WithNoBodyIsUnknownOnlyForAnApprove() {
        XCTAssertEqual(problem(502), .unconfirmed(SendProblem.unclear))
        XCTAssertNil(problem(502, approve: false))
        XCTAssertNil(problem(503, #"{"error":"runtime_offline"}"#))
        XCTAssertNil(problem(409, #"{"error":"changed","code":"CHANGED"}"#))
    }

    func testALostConnectionIsUnknownOnlyWhenSomethingMayHaveLeft() {
        func lost(_ code: URLError.Code, maySend: Bool = true) -> SendProblem? {
            SendProblem.lost(URLError(code), maySend: maySend) as? SendProblem
        }
        XCTAssertEqual(lost(.networkConnectionLost), .unconfirmed(SendProblem.unclear))
        XCTAssertEqual(lost(.timedOut), .unconfirmed(SendProblem.unclear))
        XCTAssertNil(lost(.notConnectedToInternet))
        XCTAssertNil(lost(.timedOut, maySend: false))
        XCTAssertEqual(SendProblem.lost(NotificationActionTimeout(), maySend: true) as? SendProblem, .unconfirmed(SendProblem.unclear))
        XCTAssertTrue(NotificationActions.Operation.approve(contentHash: nil).maySend)
        XCTAssertTrue(NotificationActions.Operation.retry.maySend)
        XCTAssertFalse(NotificationActions.Operation.deny.maySend)
    }

    func testARefusedSendTellsTheOwnerInTheNotification() {
        let person = NotificationActions.classify(SendProblem.personOnly("Only you can approve this."))
        XCTAssertEqual(NotificationActions.followUp(for: person), .notify("Only you can approve this."))
        let kept = NotificationActions.classify(SendProblem.notSent("Not sent."))
        XCTAssertEqual(NotificationActions.followUp(for: kept), .notify("Not sent."))
        let closed = NotificationActions.classify(SendProblem.unconfirmed("This may have gone out."))
        XCTAssertEqual(NotificationActions.followUp(for: closed), .replace("This may have gone out."))
    }

    func testRevokeMatchesByTagThreadOrInboxId() {
        let info: [AnyHashable: Any] = ["tag": "approval-ap1", "data": ["inboxId": "approval:ap1"]]
        XCTAssertTrue(NotificationActions.matches(identifier: "uuid-1", threadId: "", userInfo: info,
                                                  inboxIds: [], tags: ["approval-ap1"]))
        XCTAssertTrue(NotificationActions.matches(identifier: "uuid-1", threadId: "", userInfo: ["data": ["inboxId": "approval:ap1"]],
                                                  inboxIds: [], tags: ["approval-ap1"]))
        XCTAssertTrue(NotificationActions.matches(identifier: "approval-ap1", threadId: "", userInfo: [:],
                                                  inboxIds: [], tags: ["approval-ap1"]))
        XCTAssertTrue(NotificationActions.matches(identifier: "followup-approval:ap1", threadId: "", userInfo: [:],
                                                  inboxIds: ["approval:ap1"], tags: []))
        XCTAssertFalse(NotificationActions.matches(identifier: "uuid-2", threadId: "t9", userInfo: ["data": ["inboxId": "approval:ap2"]],
                                                   inboxIds: ["approval:ap1"], tags: ["approval-ap1"]))
    }

    func testCategoriesHaveTheContractButtonsInOrder() {
        let byId = Dictionary(uniqueKeysWithValues: NotificationCategories.all().map { ($0.identifier, $0) })
        XCTAssertEqual(byId["APPROVAL_INLINE"]?.actions.map(\.identifier), ["APPROVE", "DENY", "REPLY"])
        XCTAssertEqual(byId["APPROVAL_REVIEW"]?.actions.map(\.identifier), ["REVIEW", "DENY", "REPLY"])
        XCTAssertEqual(byId["BOT_REPLY"]?.actions.map(\.identifier), ["REPLY", "OPEN"])
        XCTAssertEqual(byId["RUN_DONE"]?.actions.map(\.identifier), ["OPEN"])
        XCTAssertEqual(byId["NEEDS_FIX"]?.actions.map(\.identifier), ["RETRY", "SNOOZE"])
        XCTAssertEqual(byId["COMPUTER_ALERT"]?.actions.map(\.identifier), ["OPEN"])
        // An agent's message: Reply runs in the background, Open brings the app up.
        XCTAssertEqual(byId["AGENT_MESSAGE"]?.actions.map(\.identifier), ["REPLY", "OPEN"])
        XCTAssertTrue(byId["AGENT_MESSAGE"]?.actions.first is UNTextInputNotificationAction)
        XCTAssertFalse(byId["AGENT_MESSAGE"]?.actions.first?.options.contains(.foreground) ?? true)
        XCTAssertTrue(byId["AGENT_MESSAGE"]?.actions.last?.options.contains(.foreground) ?? false)
        for action in byId["APPROVAL_INLINE"]?.actions ?? [] {
            XCTAssertTrue(action.options.contains(.authenticationRequired))
            XCTAssertFalse(action.options.contains(.foreground))
        }
    }

    func testKernelApprovalLinkAndCategory() {
        XCTAssertEqual(DeepLink.parse(url: URL(string: "allternit://inbox/kernel/rt1/req%3A9")!),
                       .kernelApproval(runtimeId: "rt1", requestId: "req:9"))
        let category = NotificationCategories.all().first { $0.identifier == "KERNEL_APPROVAL" }
        // Open only: never Approve or Deny from the lock screen.
        XCTAssertEqual(category?.actions.map(\.identifier), ["OPEN"])
    }

    func testDeepLinks() {
        XCTAssertEqual(DeepLink.parse(url: URL(string: "allternit://inbox/approval%3Aap1")!), .inboxItem("approval:ap1"))
        // Hand-off: the control's link, the path, and the web/Android shortcut all open the composer.
        XCTAssertEqual(DeepLink.parse(url: URL(string: "allternit://handoff")!), .handoff)
        XCTAssertEqual(DeepLink.parse(url: URL(string: "https://m.allternit.com/?allternit_open=handoff")!), .handoff)
        XCTAssertEqual(DeepLink.parse(url: URL(string: "allternit://bot/b1/chat?prompt=hello%20there")!),
                       .botChat(botId: "b1", prompt: "hello there"))
        XCTAssertEqual(DeepLink.parse(url: URL(string: "allternit://call/main")!), .callMain)
        XCTAssertEqual(DeepLink.parse(url: URL(string: "allternit://routine/r1")!), .routine("r1"))
        XCTAssertEqual(DeepLink.parse(url: URL(string: "https://m.allternit.com/inbox/attention:at9")!), .inboxItem("attention:at9"))
    }

    func testAgentMessagePushOpensItsThreadElseItsSession() {
        // A bot's session: the cloud's thread link wins.
        XCTAssertEqual(DeepLink.forPush(urlPath: "/?allternit_thread=t1&bot=b1", event: "agent.message.sent", sessionId: "ses_1"),
                       .thread(botId: "b1", threadId: "t1"))
        // No bot (a chat, Gizzi Code): url is "/", so the session opens.
        XCTAssertEqual(DeepLink.forPush(urlPath: "/", event: "agent.message.sent", sessionId: "ses_1"), .session("ses_1"))
        XCTAssertEqual(DeepLink.forPush(urlPath: nil, event: "thread.needs_user", sessionId: "ses_2"), .session("ses_2"))
        // Other events keep their old behaviour: no link, nothing opens.
        XCTAssertNil(DeepLink.forPush(urlPath: "/", event: "agent.run.completed", sessionId: "ses_1"))
        XCTAssertNil(DeepLink.forPush(urlPath: "/", event: "agent.message.sent", sessionId: "  "))
    }

    func testAgentBrowserButtonsMapToTheirCalls() {
        let data: [String: Any] = ["approval_id": "ap_1", "run_id": "run_1", "computer_id": "cmp_1"]
        XCTAssertEqual(NotificationActions.aciOperation(category: "ACI_APPROVAL", action: .approve, data: data), .approve(approvalId: "ap_1"))
        XCTAssertEqual(NotificationActions.aciOperation(category: "ACI_APPROVAL", action: .deny, data: data), .deny(approvalId: "ap_1"))
        XCTAssertEqual(NotificationActions.aciOperation(category: "ACI_HUMAN", action: .continueRun, data: data), .humanDone(computerId: "cmp_1"))
        XCTAssertEqual(NotificationActions.aciOperation(category: "ACI_HUMAN", action: .stop, data: data), .stop(runId: "run_1"))
        // A button that does not belong to the category, or a push with no id, does nothing.
        XCTAssertNil(NotificationActions.aciOperation(category: "ACI_HUMAN", action: .approve, data: data))
        XCTAssertNil(NotificationActions.aciOperation(category: "ACI_APPROVAL", action: .approve, data: [:]))
    }

    func testAnAskIdSendsDoneForThatAsk() {
        let data: [String: Any] = ["ask_id": "ask_1", "run_id": "run_1", "computer_id": "cmp_1"]
        for category in ["ACI_HUMAN", "ACI_HUMAN_ASK"] {
            XCTAssertEqual(NotificationActions.aciOperation(category: category, action: .continueRun, data: data),
                           .askDone(computerId: "cmp_1", askId: "ask_1"))
            XCTAssertEqual(NotificationActions.aciOperation(category: category, action: .stop, data: data), .stop(runId: "run_1"))
        }
        let ask = NotificationCategories.all().first { $0.identifier == "ACI_HUMAN_ASK" }
        XCTAssertEqual(ask?.actions.first?.title, "Click when done")
        XCTAssertTrue(ask?.actions.first?.options.contains(.authenticationRequired) ?? false)
    }

    func testMCPEventCategoriesAndActions() {
        let byId = Dictionary(uniqueKeysWithValues: NotificationCategories.all().map { ($0.identifier, $0) })
        XCTAssertEqual(byId["MCP_EVENT"]?.actions.map(\.identifier), ["OPEN"])
        XCTAssertEqual(byId["MCP_WATCH"]?.actions.map(\.identifier), ["OPEN"])
        XCTAssertTrue(byId["MCP_EVENT"]?.actions.first?.options.contains(.foreground) ?? false)
        XCTAssertTrue(byId["MCP_WATCH"]?.actions.first?.options.contains(.foreground) ?? false)
        let approval = byId["MCP_EVENT_APPROVAL"]?.actions ?? []
        XCTAssertEqual(approval.map(\.identifier), ["APPROVE", "DENY"])
        XCTAssertTrue(approval[0].options.contains(.authenticationRequired))
        XCTAssertFalse(approval[0].options.contains(.foreground))
        XCTAssertTrue(approval[1].options.contains(.destructive))
        XCTAssertFalse(approval[1].options.contains(.foreground))
    }

    func testMCPEventApprovalButtonsRouteToTheRunCall() {
        let data: [String: Any] = ["run_id": "j1", "rule_id": "r1", "connector": "gmail", "subscription_id": "s1", "summary": "Send reply?"]
        XCTAssertEqual(NotificationActions.mcpEventRunCall(category: "MCP_EVENT_APPROVAL", action: .approve, data: data),
                       .init(connector: "gmail", subscriptionId: "s1", runId: "j1", verb: "approve"))
        XCTAssertEqual(NotificationActions.mcpEventRunCall(category: "MCP_EVENT_APPROVAL", action: .deny, data: data)?.verb, "deny")
        // Wrong category, a button the category lacks, or a missing run id does nothing.
        XCTAssertNil(NotificationActions.mcpEventRunCall(category: "MCP_EVENT", action: .approve, data: data))
        XCTAssertNil(NotificationActions.mcpEventRunCall(category: "MCP_EVENT_APPROVAL", action: .open, data: data))
        XCTAssertNil(NotificationActions.mcpEventRunCall(category: "MCP_EVENT_APPROVAL", action: .approve, data: ["connector": "gmail", "subscription_id": "s1"]))
    }

    func testMCPEventTapTargets() {
        XCTAssertEqual(DeepLink.forPush(urlPath: "/?allternit_thread=t1&bot=b1", event: "mcp.event", sessionId: nil),
                       .thread(botId: "b1", threadId: "t1"))
        XCTAssertEqual(DeepLink.forPush(urlPath: "/?allternit_open=inbox", event: "mcp.event", sessionId: nil), .inbox)
    }
}

/// MCP Events 3.11B: Raise limit picks the route per kind, and a notify-pref change sends the key with its mode.
final class McpEventsSettingsTests: XCTestCase {
    func testCountsAndWindowLabelsReadNaturally() {
        XCTAssertEqual(McpWatchStrip.eventCountText(1), "1 event")
        XCTAssertEqual(McpWatchStrip.eventCountText(3), "3 events")
        XCTAssertEqual(EventNotifyPrefs.windowText(7200), "2 hours")
        XCTAssertEqual(EventNotifyPrefs.windowText(3600), "1 hour")
        XCTAssertEqual(EventNotifyPrefs.windowText(2700), "45 minutes")
    }

    private func json<T: Encodable>(_ value: T) throws -> [String: Any] {
        let data = try JSONEncoder().encode(value)
        return try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
    }

    func testRaiseLimitForAWatchPutsPerDayOnThatWatch() throws {
        let r = McpWakeLimitRaise.make(watchId: "w 1", budgetReached: "watch", current: 20)
        XCTAssertEqual(r.path, "mcp/watches/w%201/wake-limit")
        XCTAssertEqual(try json(r.body) as NSDictionary, ["perDay": 40] as NSDictionary)
    }

    func testRaiseLimitForTheUserPutsPerUserPerDay() throws {
        let r = McpWakeLimitRaise.make(watchId: "w1", budgetReached: "user", current: 60)
        XCTAssertEqual(r.path, "mcp/wake-limits")
        XCTAssertEqual(try json(r.body) as NSDictionary, ["perUserPerDay": 120] as NSDictionary)
    }

    func testRaiseLimitForSpendPutsOneMoreDollar() throws {
        let r = McpWakeLimitRaise.make(watchId: "w1", budgetReached: "spend", current: 1)
        XCTAssertEqual(r.path, "mcp/wake-limits")
        XCTAssertEqual(try json(r.body) as NSDictionary, ["spendPerDayUsd": 2] as NSDictionary)
    }

    func testRaiseLimitStopsAtTheCaps() {
        XCTAssertEqual(McpWakeLimitRaise.make(watchId: "w", budgetReached: "watch", current: 990).newValue, 1000)
        XCTAssertEqual(McpWakeLimitRaise.make(watchId: "w", budgetReached: "user", current: 980).newValue, 1000)
        XCTAssertEqual(McpWakeLimitRaise.make(watchId: "w", budgetReached: "spend", current: 99.5).newValue, 100)
        XCTAssertTrue(McpWakeLimitRaise.atMax(kind: .watch, current: 1000))
        XCTAssertTrue(McpWakeLimitRaise.atMax(kind: .spend, current: 100))
        XCTAssertFalse(McpWakeLimitRaise.atMax(kind: .spend, current: 99))
    }

    func testNoBudgetKindMeansTheWatchItself() {
        XCTAssertEqual(McpWakeLimitRaise.kind(of: nil), .watch)
        XCTAssertEqual(McpWakeLimitRaise.current(kind: .watch, wakeLimit: nil, limits: nil), 20)
    }

    func testChangingAPrefSendsTheKeyWithItsMode() throws {
        let before = EventNotifyPrefs(items: [.init(key: "app_event", mode: .digest)], digestWindowSeconds: 3600)
        let after = before.setting("mcp_event_approval", .mute).setting("app_event", .push)
        let body = try json(after)
        XCTAssertEqual(body["digestWindowSeconds"] as? Int, 3600)
        let items = try XCTUnwrap(body["items"] as? [[String: String]])
        XCTAssertEqual(items, [["key": "mcp_event_approval", "mode": "mute"], ["key": "app_event", "mode": "push"]])
        XCTAssertEqual(after.mode(of: "mcp_event_approval"), .mute)
    }

    func testUnsetKeysUseTheDefaults() {
        let prefs = EventNotifyPrefs(items: [], digestWindowSeconds: 3600)
        XCTAssertEqual(prefs.mode(of: "mcp_watch_attention"), .push)
        XCTAssertEqual(prefs.mode(of: "stripe:invoice.paid"), .digest)
    }
}
