import XCTest
@testable import Allternit

private final class StubTeamAPI: TeamStartAPI, @unchecked Sendable {
    var calls: [String] = []
    var threads: [TeamThreadDraft] = []
    var existing: [MeetRosterBot] = []
    var failProject = false
    private var n = 0

    func roster() async throws -> [MeetRosterBot] { existing }
    func createBot(templateId: String, makeMain: Bool) async throws -> String { calls.append("bot:\(templateId)"); return "bot-\(templateId)" }
    func installRoutine(botId: String, botName: String, title: String, prompt: String, cron: String?, event: String?, enabled: Bool) async throws {
        XCTAssertFalse(enabled)
        calls.append("routine:\(botId)")
    }
    func createProject(title: String, description: String, metadata: String) async throws -> String {
        if failProject { throw TeamStartError("boom") }
        calls.append("project"); return "proj-1"
    }
    func setProjectBots(projectId: String, botIds: [String]) async throws { calls.append("setBots:\(botIds.count)") }
    var started: [(threadId: String, text: String)] = []
    func startThreads(projectId: String, threads: [(threadId: String, text: String)]) async throws {
        calls.append("start:\(threads.count)"); started = threads
    }
    func createThread(_ thread: TeamThreadDraft) async throws -> String {
        n += 1; calls.append("thread:\(thread.title)"); threads.append(thread); return "t\(n)"
    }
}

final class TeamTemplateStarterTests: XCTestCase {
    private var team: MeetTeamTemplate? { MeetBotCatalogData.teams.first(where: { !$0.plan.isEmpty && !$0.routines.isEmpty }) ?? MeetBotCatalogData.teams.first }

    func testStartOrderBotsProjectBotsThreadsThenPausedRoutines() async throws {
        let template = try XCTUnwrap(team)
        let api = StubTeamAPI()
        try await TeamTemplateStarterImpl(api: api).start(template, brief: "Ship the billing fix")
        let firstBot = api.calls.firstIndex(where: { $0.hasPrefix("bot:") })
        let project = try XCTUnwrap(api.calls.firstIndex(of: "project"))
        let setBots = try XCTUnwrap(api.calls.firstIndex(where: { $0.hasPrefix("setBots:") }))
        let firstThread = try XCTUnwrap(api.calls.firstIndex(where: { $0.hasPrefix("thread:") }))
        let lastThread = try XCTUnwrap(api.calls.lastIndex(where: { $0.hasPrefix("thread:") }))
        if let firstBot { XCTAssertLessThan(firstBot, project) }
        XCTAssertLessThan(project, setBots)
        XCTAssertLessThan(setBots, firstThread)
        XCTAssertEqual(api.calls.filter { $0.hasPrefix("thread:") }.count, template.plan.count)
        // Team routines come after the last thread (bot-template routines come with their bots, before the project).
        let teamRoutines = api.calls.indices.filter { api.calls[$0].hasPrefix("routine:") && $0 > lastThread }
        XCTAssertEqual(teamRoutines.count, template.routines.filter { $0.cron != nil || $0.event != nil }.count)
        // The kickoff is last, for the roots only, and carries the brief.
        let roots = template.plan.filter { $0.dependsOn.isEmpty }
        XCTAssertEqual(api.calls.last, "start:\(roots.count)")
        XCTAssertEqual(api.started.count, roots.count)
        XCTAssertTrue(api.started.allSatisfy { $0.text.contains("Ship the billing fix") })
    }

    func testThreadsFollowDependsOnOrderAndCarryChecklist() async throws {
        let template = try XCTUnwrap(team)
        let api = StubTeamAPI()
        try await TeamTemplateStarterImpl(api: api).start(template, brief: "Ship the billing fix")
        XCTAssertEqual(api.threads.map(\.title), template.plan.map(\.title))
        for (step, thread) in zip(template.plan, api.threads) {
            XCTAssertEqual(thread.dependsOn.count, step.dependsOn.count)
            XCTAssertEqual(thread.status, step.dependsOn.isEmpty ? "idle" : "queued")
            XCTAssertEqual(thread.todo?.count ?? 0, step.checklist.count)
            XCTAssertEqual(thread.kind, template.routines.isEmpty ? "task" : "standing")
        }
    }

    func testEmptyBriefIsRefusedBeforeAnythingIsMade() async throws {
        let template = try XCTUnwrap(team)
        let api = StubTeamAPI()
        do {
            try await TeamTemplateStarterImpl(api: api).start(template, brief: "  \n")
            XCTFail("expected an error")
        } catch {
            XCTAssertTrue(api.calls.isEmpty)
        }
    }

    func testFailureNamesWhatWasMade() async throws {
        let template = try XCTUnwrap(team)
        let api = StubTeamAPI()
        api.failProject = true
        do {
            try await TeamTemplateStarterImpl(api: api).start(template, brief: "Ship the billing fix")
            XCTFail("expected an error")
        } catch {
            XCTAssertTrue(error.localizedDescription.contains("create the project"))
        }
        XCTAssertFalse(api.calls.contains(where: { $0.hasPrefix("thread:") }))
    }
}
