import XCTest
@testable import Allternit

/// I22: `choices[]` decoding, its fallback, the phone ready rule and the
/// thinking table lookup.
final class RuntimeChoicesTests: XCTestCase {
    private func choice(_ id: String, _ kind: RuntimeChoice.Kind, plan: String? = nil) -> RuntimeChoice {
        RuntimeChoice(id: id, kind: kind, name: id, plan: plan)
    }

    private func ready(_ c: RuntimeChoice, signedIn: Bool = true, connected: Set<String> = []) -> RuntimeChoiceReadiness {
        RuntimeRegistry.readiness(of: c, signedIn: signedIn) { connected.contains($0) }
    }

    func testCloudReadyWhenSignedIn() {
        XCTAssertEqual(ready(choice("cloud", .cloud)), .ready)
        XCTAssertEqual(ready(choice("cloud", .cloud), signedIn: false), .needs(action: "Sign in"))
    }

    func testPlanReadyOnlyWhenConnected() {
        let plan = choice("plan:claude", .plan, plan: "claude")
        XCTAssertEqual(ready(plan, connected: ["claude"]), .ready)
        XCTAssertEqual(ready(plan, connected: ["chatgpt"]), .needs(action: "Connect"))
    }

    func testCliNeverReadyOnPhone() {
        XCTAssertEqual(ready(choice("cli:claude", .cli), connected: ["claude"]), .needs(action: "Needs a computer"))
    }

    func testPlanConnectedNeedsOnRowWithModel() {
        var on = ConnectionWire(id: "claude", state: .on)
        XCTAssertFalse(RuntimeRegistry.isPlanConnected("claude", rows: ["claude": on]))
        on.models = ["claude-sonnet-5-5"]
        XCTAssertTrue(RuntimeRegistry.isPlanConnected("claude", rows: ["claude": on]))
        on.state = .needs
        XCTAssertFalse(RuntimeRegistry.isPlanConnected("claude", rows: ["claude": on]))
    }

    func testChoicesDecodeAndOlderServerFallsBack() throws {
        let withChoices = #"""
        {"version":3,"runtimes":[{"id":"claude","name":"Claude Code","tool":"claude-cli"}],
         "choices":[{"id":"cloud","kind":"cloud","name":"Allternit Cloud","brains":"any"},
                    {"id":"plan:claude","kind":"plan","name":"Claude","plan":"claude","provider":"plan-claude"},
                    {"id":"cli:claude","kind":"cli","name":"Claude Code","runtime":"claude","tool":"claude-cli"}]}
        """#
        let body = try JSONDecoder().decode(RuntimesBody.self, from: Data(withChoices.utf8))
        XCTAssertEqual(RuntimeRegistry.choices(in: body).map(\.id), ["cloud", "plan:claude", "cli:claude"])

        let old = #"{"version":3,"runtimes":[{"id":"claude","name":"Claude Code","tool":"claude-cli"},{"id":"allternit","name":"Allternit"}]}"#
        let oldBody = try JSONDecoder().decode(RuntimesBody.self, from: Data(old.utf8))
        XCTAssertNil(oldBody.choices)
        XCTAssertEqual(RuntimeRegistry.choices(in: oldBody).map(\.id), ["cloud", "cli:claude"])
    }

    func testThinkingLookupFirstMatchWins() throws {
        let json = #"""
        {"version":1,"vendors":{"claude":{"term":"Effort","labels":{"low":"Low","high":"High"}}},
         "models":[{"match":["claude-opus-5-5*"],"vendor":"claude","levels":["low","high"],"default":"low"},
                   {"match":["claude-opus-5*"],"vendor":"claude","levels":["high"],"default":"high"}]}
        """#
        let table = try JSONDecoder().decode(ModelThinkingTable.self, from: Data(json.utf8))
        let t = try XCTUnwrap(table.thinking(for: "anthropic/Claude-Opus-5.5-x"))
        XCTAssertEqual(t.levels, ["low", "high"])
        XCTAssertEqual(t.defaultLevel, "low")
        XCTAssertEqual(t.term, "Effort")
        XCTAssertEqual(t.label("high"), "High")
        XCTAssertEqual(table.thinking(for: "claude-opus-5-1")?.levels, ["high"])
        XCTAssertNil(table.thinking(for: "gpt-6"))
    }
}

final class PairedVersionTests: XCTestCase {
    func testOnlyLiveRecentVersionsAreCurrent() throws {
        let stamp = "2026-12-21T05:00:00.123Z"
        let now = try XCTUnwrap(DevicePairingView.parseDate(stamp))
        func label(_ report: String?, _ online: Bool, _ age: TimeInterval) -> String {
            DevicePairingView.versionText("1.1.36", reportedAt: report, online: online,
                                          now: now.addingTimeInterval(age))
        }
        XCTAssertEqual(label(stamp, true, 45), "v1.1.36")
        XCTAssertEqual(label(stamp, false, 45), "Last known v1.1.36")
        XCTAssertEqual(label(stamp, true, 121), "Last known v1.1.36")
        XCTAssertEqual(label(nil, true, 0), "Last known v1.1.36")
        XCTAssertEqual(label("invalid", true, 0), "Last known v1.1.36")
    }
}
