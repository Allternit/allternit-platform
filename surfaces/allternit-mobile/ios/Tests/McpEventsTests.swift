import XCTest
@testable import Allternit

final class McpEventsTests: XCTestCase {
    func testNoChatGreysOutTheFirstChoiceAndSelectsTheSecond() {
        let none = McpWatchChoice.choices(hasChat: false)
        XCTAssertEqual(none[0].title, "While this chat is open")
        XCTAssertFalse(none[0].enabled)
        XCTAssertTrue(none[0].reason.hasPrefix("No chat is open"))
        XCTAssertEqual(none[1].title, "Even when the chat is closed")
        XCTAssertTrue(none[1].enabled)
        XCTAssertEqual(McpWatchChoice.initial(hasChat: false), .webhook)

        let chat = McpWatchChoice.choices(hasChat: true)
        XCTAssertTrue(chat[0].enabled)
        XCTAssertEqual(McpWatchChoice.initial(hasChat: true), .poll)
    }

    func testOverviewDecodesTheC10ShapesAndToleratesMissingLists() throws {
        let json = """
        {"subscriptions":[{"id":"sub1","connectorId":"linear","name":"issue.assigned","botId":"bot1","status":"active","eventCount":2},
                          {"id":"sub2","connectorId":"github","name":"pr.opened","botId":"bot1","status":"needs_reauth"}],
         "watches":[{"watchId":"w1","server":"allternit","event":"approval.requested","eventCount":1,"state":"active","mode":"webhook"}],
         "rules":[{"id":"r1","connectorId":"linear","subscriptionId":"sub1","config":{"botId":"bot1","instructions":"Plan the issue","paused":false}}],
         "recent":[{"at":"2026-12-04T12:00:00Z","connectorId":"linear","event":"issue.assigned","text":"Assigned"}],
         "webhooks":[{"id":"wh1","name":"Deploys","target":"bot1","lastDeliveryAt":null,"status":"active"}]}
        """
        let o = try JSONDecoder().decode(McpEventsOverview.self, from: Data(json.utf8))
        XCTAssertEqual(o.subscriptions.count, 2)
        XCTAssertEqual(o.webhooks.first?.name, "Deploys")
        XCTAssertEqual(o.rules.first?.config?.instructions, "Plan the issue")
        XCTAssertEqual(o.summary, "2 watching · 1 needs sign-in")

        let old = try JSONDecoder().decode(McpEventsOverview.self, from: Data("{\"subscriptions\":[]}".utf8))
        XCTAssertEqual(old.watches.count + old.rules.count + old.webhooks.count, 0)
        XCTAssertNil(old.summary)

        let hist = try JSONDecoder().decode([String: [McpWatchHistoryEntry]].self,
            from: Data("{\"history\":[{\"at\":\"2026-12-04T12:00:00Z\",\"kind\":\"wake\",\"eventCount\":3}]}".utf8))
        XCTAssertEqual(hist["history"]?.first?.line, "Woke (3 events)")
    }

    func testTemplatePrefillCarriesFilterDigestAndInstruction() throws {
        let json = """
        {"id":"t1","origin":"allternit","author":"Allternit","title":"PR opened, review it","description":"d",
         "source":{"kind":"connector","connector":"github"},"event":"pull_request.opened","mode":"wake",
         "when":[{"path":"draft","op":"eq","value":false}],"instruction":"Review this PR","digestWindowSeconds":300}
        """
        let t = try JSONDecoder().decode(McpEventTemplate.self, from: Data(json.utf8))
        XCTAssertTrue(t.isOfficial)
        let req = McpStartWatchRequest(template: t, server: "gh-connector", sessionId: nil, delivery: .webhook, botId: "bot1")
        XCTAssertEqual(req.server, "gh-connector")
        XCTAssertEqual(req.event, "pull_request.opened")
        XCTAssertEqual(req.session_id, "")
        XCTAssertEqual(req.bot_id, "bot1")
        XCTAssertEqual(req.when, [McpWhenFilter(path: "draft", op: "eq", value: .bool(false))])
        XCTAssertEqual(req.digestWindowSeconds, 300)
        XCTAssertEqual(req.instruction, "Review this PR")
        let poll = McpStartWatchRequest(template: t, server: "gh", sessionId: "s1", delivery: .poll, botId: "bot1")
        XCTAssertNil(poll.bot_id)
    }

    func testOfficialAndCommunityTemplatesSplitByOrigin() throws {
        func make(_ id: String, _ origin: String) throws -> McpEventTemplate {
            let j = "{\"id\":\"\(id)\",\"origin\":\"\(origin)\",\"title\":\"T\",\"description\":\"d\",\"source\":{\"kind\":\"allternit\"},\"event\":\"e\",\"mode\":\"watch\",\"instruction\":\"i\"}"
            return try JSONDecoder().decode(McpEventTemplate.self, from: Data(j.utf8))
        }
        let (official, community) = McpEventsListView.split([try make("a", "allternit"), try make("b", "community")])
        XCTAssertEqual(official.map(\.id), ["a"])
        XCTAssertEqual(community.map(\.id), ["b"])
        XCTAssertTrue(official[0].isAllternitSource)
    }

    func testChipPerTriggerKind() throws {
        let json = """
        {"subscriptions":[{"id":"sub1","connectorId":"linear","name":"issue.assigned"}],
         "watches":[{"watchId":"w1","server":"allternit","event":"approval.requested","eventCount":2,"state":"active"}],
         "rules":[{"id":"r1","connectorId":"linear","subscriptionId":"sub1","config":{"botId":"bot1","instructions":"Plan the issue","paused":false}}],
         "webhooks":[{"id":"wh1","name":"Deploys","target":"bot1","status":"active"}]}
        """
        let o = try JSONDecoder().decode(McpEventsOverview.self, from: Data(json.utf8))
        let tasks = McpEventTask.from(o) { $0 == "bot1" ? "Gizzi" : nil }
        func chip(_ t: String) -> String? { tasks.first { $0.title.contains(t) }?.trigger.label }
        XCTAssertEqual(tasks.count, 3)
        XCTAssertEqual(chip("Issue assigned"), "App event")
        XCTAssertEqual(chip("Approval requested"), "Allternit event")
        XCTAssertEqual(chip("Deploys"), "Webhook")
        XCTAssertTrue(tasks.first { $0.kind == .rule }!.sub.contains("wakes Gizzi"))
        XCTAssertEqual(tasks.first { $0.kind == .rule }!.title, "Linear · Issue assigned")
        XCTAssertEqual(tasks.first { $0.kind == .watch }!.title, "Allternit · Approval requested")
        XCTAssertNil(tasks.first { $0.kind == .watch }!.sessionId)
    }

    func testConnectorLabelsUseBrandNames() {
        XCTAssertEqual(McpEventsStore.label("github"), "GitHub")
        XCTAssertEqual(McpEventsStore.label("google_calendar"), "Google Calendar")
        XCTAssertEqual(McpEventsStore.label("allternit-core"), "Allternit")
        XCTAssertEqual(McpEventsStore.label("acme"), "Acme")
    }

    func testWatchWithSessionCarriesIt() throws {
        let json = """
        {"watches":[{"watchId":"w1","server":"stripe","event":"payment.failed","sessionId":"s9"}]}
        """
        let o = try JSONDecoder().decode(McpEventsOverview.self, from: Data(json.utf8))
        let t = McpEventTask.from(o) { _ in nil }[0]
        XCTAssertEqual(t.title, "Stripe · Payment failed")
        XCTAssertEqual(t.sessionId, "s9")
    }
}
