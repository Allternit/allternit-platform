#if DEBUG
import SwiftUI
import UIKit

/// `-AgentsWallDemo` (DEBUG only): two fake agents and a drawn frame, so the
/// Agents section can be shown without a signed-in account. Not in Release.
enum ACIAgentsDemo {
    private static func row(_ id: String, _ name: String, _ app: String, _ status: ComputerAgentStatus, _ n: Int, _ step: String) -> ComputerAgent {
        ComputerAgent(runId: id, computerId: "c1", computerName: "Joe's Mac", target: .thisDevice, botId: name.lowercased(),
                      agentName: name, app: app, status: status, stepCount: n, step: step, frameStepId: "f\(n)",
                      startedAt: "2026-12-04T15:00:00Z", updatedAt: "2026-12-04T15:01:00Z",
                      endedAt: status.isActive ? nil : "2026-12-04T15:02:00Z")
    }

    static let rows: [ComputerAgent] = [
        row("r1", "Gizzi", "Reminders", .working, 7, "Typing the list title"),
        row("r2", "Scout", "Safari", .needsYou, 12, "Enter the 6-digit sign-in code"),
        row("r3", "Ledger", "Notes", .done, 21, "Saved Standup notes"),
    ]
    static let cursors: [String: ComputerAgentCursor] = [
        "r1": .init(x: 0.45, y: 0.5), "r2": .init(x: 0.6, y: 0.4), "r3": .init(x: 0.3, y: 0.6),
    ]

    /// A plain drawn "app window", the way the web mockup does it.
    static func frame(for agent: ComputerAgent) -> Data? {
        let size = CGSize(width: 480, height: 300)
        let img = UIGraphicsImageRenderer(size: size).image { ctx in
            UIColor(white: 0.98, alpha: 1).setFill(); ctx.fill(CGRect(origin: .zero, size: size))
            UIColor(white: 0.93, alpha: 1).setFill(); ctx.fill(CGRect(x: 0, y: 0, width: 130, height: 300))
            UIColor(red: 0.98, green: 0.9, blue: 0.6, alpha: 1).setFill()
            ctx.fill(CGRect(x: 12, y: 70, width: 106, height: 22))
            UIColor(white: 0.85, alpha: 1).setFill()
            for (i, w) in [300.0, 260.0, 200.0].enumerated() { ctx.fill(CGRect(x: 150, y: 40 + Double(i) * 18, width: w, height: 8)) }
        }
        return img.pngData()
    }

    static func steps(for agent: ComputerAgent) -> [ComputerHistoryStep] {
        let thumb = frame(for: agent).map { "data:image/png;base64," + $0.base64EncodedString() }
        return (1...5).map { i in
            ComputerHistoryStep(id: "s\(i)", runId: agent.runId, at: "2026-12-04T15:0\(i):00Z",
                                label: ["Opened Notes", "Clicked New note", "Typed the title", "Typed the list", "Saved Standup notes"][i - 1],
                                ok: true, thumbnail: thumb, snapshot: true)
        }
    }
}
#endif
