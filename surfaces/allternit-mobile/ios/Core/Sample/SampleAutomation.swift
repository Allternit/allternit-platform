#if DEBUG
import Foundation

/// Automation Tasks for `-sample-workspace`: contract format 1 answers
/// (docs/contracts/automation-tasks/fixtures, with this sample's bots).
/// `-sample-automation=old|offline|empty|error|slow|brain` picks a state;
/// `-automation-open=<flow id>[/<run id>]` opens a sheet.
/// In the JSON, "@-12" is 12 minutes ago, "@computer" the sample computer and
/// "@zone" this phone's time zone.
final class SampleAutomation: @unchecked Sendable {
    static let shared = SampleAutomation()

    private let lock = NSLock()
    private var flows: [[String: Any]]
    private var runs: [[String: Any]]
    private let state = launchArgumentValue("sample-automation") ?? ""

    private init() {
        let now = Date()
        flows = Self.rows(Self.flowsJSON, now)
        runs = Self.rows(Self.runsJSON, now)
        // Past runs that finished, for the calendar's checks.
        for (id, weekday) in [("atm_site0001", 2), ("atm_payout01", 5), ("atm_news0001", 6)] {
            for back in 1...30 {
                guard let day = Calendar.current.date(byAdding: .day, value: -back, to: now),
                      Calendar.current.component(.weekday, from: day) == weekday else { continue }
                let at = SampleWorkspace.iso(day)
                runs.append(Self.run(id: "run_\(id)_\(back)", flow: flows.first { $0["id"] as? String == id } ?? [:], state: "done", at: at, ended: at))
            }
        }
        if state == "brain", let at = runs.firstIndex(where: { $0["id"] as? String == "run_needsyou01" }) {
            runs[at]["needsYou"] = ["reason": "brain", "stepId": "review", "message": "Connect a brain to do this."]
        }
    }

    func answer(method: String, parts: [String], body: Data?) -> SampleWorkspaceAPI.Answer? {
        let account = parts.first == "account-automations"
        guard account || (parts.count > 1 && parts[0] == "automation" && ["items", "flows", "runs"].contains(parts[1])) else { return nil }
        lock.lock()
        defer { lock.unlock() }
        if !account {
            switch state {
            case "old": return SampleWorkspaceAPI.json(["error": "not_found"], status: 404)
            case "offline": return SampleWorkspaceAPI.json(["error": "runtime_offline"], status: 503)
            case "error": return Self.refuse(500, "internal", "Something went wrong. Try again.")
            case "slow": Thread.sleep(forTimeInterval: 60)
            default: break
            }
        }
        if state == "empty" {
            return SampleWorkspaceAPI.json(["items": [Any](), "nextCursor": NSNull(), "automations": [Any](), "runs": [Any]()])
        }
        let payload = body.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] } ?? [:]
        let rest = account ? ["flows"] + parts.dropFirst() : Array(parts.dropFirst())
        switch (method, rest.count) {
        case ("GET", 1) where rest[0] == "items":
            return SampleWorkspaceAPI.json(["items": items(), "nextCursor": NSNull()])
        case ("GET", 1) where rest[0] == "flows":
            return SampleWorkspaceAPI.json(["automations": flows.map { ["definition": $0] }])
        case ("GET", 1):
            return SampleWorkspaceAPI.json(["runs": runs.map(Self.summary)])
        case ("GET", 2), ("PUT", 2):
            if rest[0] == "runs" { return one(run: rest[1]) }
            guard let at = flows.firstIndex(where: { $0["id"] as? String == rest[1] }) else { break }
            if method == "PUT", var next = payload["definition"] as? [String: Any] {
                guard next["version"] as? Int == flows[at]["version"] as? Int else {
                    return Self.refuse(409, "stale_version", "This changed somewhere else. Reload and try again.")
                }
                next["version"] = (flows[at]["version"] as? Int ?? 1) + 1
                flows[at] = next
            }
            return SampleWorkspaceAPI.json(["definition": flows[at]])
        case ("GET", 3) where rest[2] == "runs":
            return SampleWorkspaceAPI.json(["runs": runs.filter { $0["automationId"] as? String == rest[1] }.map(Self.summary)])
        case ("POST", 3) where rest[2] == "run":
            guard let flow = flows.first(where: { $0["id"] as? String == rest[1] }) else { break }
            let id = "run_hand\(runs.count)"
            runs.insert(Self.run(id: id, flow: flow, state: "running", at: SampleWorkspace.iso(Date()), ended: nil), at: 0)
            return one(run: id)
        case ("POST", 3) where rest[2] == "stop":
            guard let at = runs.firstIndex(where: { $0["id"] as? String == rest[1] }) else { break }
            runs[at]["state"] = "stopped"
            runs[at]["needsYou"] = nil
            runs[at]["waiting"] = nil
            runs[at]["endedAt"] = SampleWorkspace.iso(Date())
            return one(run: rest[1])
        case ("POST", 5) where rest[4] == "retry":
            return Self.refuse(409, "not_retryable", "This may already have gone out, so it can't be sent again.")
        default: break
        }
        return Self.refuse(404, "not_found", "That task isn't there any more.")
    }

    /// What the event stream says a few seconds in: a running step finishes.
    static let laterEvents = """
    event: automation.step.changed
    data: {"runId":"run_running01","step":{"stepId":"orders","state":"done","tries":1,"startedAt":null,"endedAt":null,"result":{"text":"Added 3 orders to the sheet."},"error":null}}

    event: automation.step.changed
    data: {"runId":"run_running01","step":{"stepId":"reminder","state":"running","tries":1,"startedAt":null,"endedAt":null,"result":null,"error":null}}


    """

    private func one(run id: String) -> SampleWorkspaceAPI.Answer {
        guard let run = runs.first(where: { $0["id"] as? String == id }) else {
            return Self.refuse(404, "not_found", "That run isn't there any more.")
        }
        return SampleWorkspaceAPI.json(["run": run])
    }

    private static func refuse(_ status: Int, _ code: String, _ message: String) -> SampleWorkspaceAPI.Answer {
        SampleWorkspaceAPI.json(["error": ["code": code, "message": message]], status: status)
    }

    private static func summary(_ run: [String: Any]) -> [String: Any] {
        run.filter { !["definition", "steps", "inputs"].contains($0.key) }
    }

    private static func run(id: String, flow: [String: Any], state: String, at: String, ended: String?) -> [String: Any] {
        let steps = (flow["steps"] as? [[String: Any]] ?? []).enumerated().map { index, step -> [String: Any] in
            ["stepId": step["id"] ?? "", "state": ended != nil ? "done" : (index == 0 ? "running" : "pending"), "tries": 1]
        }
        return ["id": id, "automationId": flow["id"] ?? "", "automationName": flow["name"] ?? "", "definitionVersion": 1, "state": state,
                "test": false, "start": ["kind": "time"], "createdAt": at, "startedAt": at, "endedAt": ended.map { $0 as Any } ?? NSNull(),
                "definition": flow, "steps": steps]
    }

    private func items() -> [[String: Any]] {
        let now = Date()
        let rows = flows.map { flow -> [String: Any] in
            let mine = runs.filter { $0["automationId"] as? String == flow["id"] as? String }
                .sorted { ($0["createdAt"] as? String ?? "") > ($1["createdAt"] as? String ?? "") }
            let steps = (flow["steps"] as? [[String: Any]] ?? []).filter { $0["kind"] as? String != "ask" }
            let on = flow["enabled"] as? Bool ?? true
            let live = mine.first { ["running", "waiting", "needs_you"].contains($0["state"] as? String ?? "") }
            var row: [String: Any] = [
                "id": "flow:\(flow["id"] ?? "")", "source": "flow", "kind": steps.count > 1 ? "workflow" : "task", "name": flow["name"] ?? "",
                "start": flow["start"] ?? NSNull(), "enabled": on, "status": live?["state"] ?? (on ? "on" : "off"),
                "runsOn": flow["runsOn"] ?? NSNull(), "brain": flow["brain"] ?? NSNull(), "stepCount": steps.count,
            ]
            if let last = mine.first { row["lastRun"] = ["id": last["id"], "state": last["state"], "at": last["startedAt"]] }
            return row
        }
        let day = Calendar.current.dateComponents([.year, .month, .day], from: now.addingTimeInterval(86_400))
        return rows + [
            ["id": "routine:preview-routine-1", "source": "routine", "kind": "task", "name": "Morning sales summary",
             "start": ["kind": "time", "schedule": ["type": "cron", "expression": "0 7 * * *", "timezone": SampleWorkspace.timezone]],
             "enabled": true, "status": "on", "lastRun": ["id": "r1", "state": "succeeded", "at": SampleWorkspace.ago(60 * 15, now: now)], "stepCount": 1],
            ["id": "goal:preview-goal-1", "source": "goal", "kind": "goal", "name": "Launch the spring menu", "start": NSNull(),
             "dueDate": String(format: "%04d-%02d-%02d", day.year ?? 0, day.month ?? 0, day.day ?? 0), "progress": 45, "enabled": true, "status": "on", "stepCount": 0],
            // A kind, start and state this build has never heard of.
            ["id": "flow:atm_future01", "source": "flow", "kind": "swarm", "name": "Something newer", "start": ["kind": "signal"],
             "enabled": true, "status": "resting", "stepCount": 2],
        ]
    }

    private static func rows(_ json: String, _ now: Date) -> [[String: Any]] {
        func fill(_ value: Any) -> Any {
            if let list = value as? [Any] { return list.map(fill) }
            if let object = value as? [String: Any] { return object.mapValues(fill) }
            guard let text = value as? String, text.hasPrefix("@") else { return value }
            if text == "@computer" { return SampleWorkspace.runtimeId }
            if text == "@zone" { return TimeZone.current.identifier }
            return Double(text.dropFirst()).map { SampleWorkspace.iso(now.addingTimeInterval($0 * 60)) } ?? text
        }
        let list = (try? JSONSerialization.jsonObject(with: Data(json.utf8))) as? [Any] ?? []
        return list.map(fill).compactMap { $0 as? [String: Any] }
    }

    private static let flowsJSON = #"""
[
{"format":1,"id":"atm_morning001","name":"Morning on my iPhone","version":3,"enabled":true,"runsOn":"@computer","brain":null,"start":{"kind":"ask","phrase":"Start my morning"},"inputs":[],"limits":{"maxRunsPerDay":20,"maxStepsPerRun":100},"steps":[{"id":"sum","kind":"bot","title":"Sum up my day","after":[],"botId":"preview-bot-writer","instructions":"Meetings, weather and what needs me, in five lines.","outputFields":["ordersToPack"]},{"id":"orders","kind":"replay","title":"Check today's orders","after":["sum"],"source":"teach","skillId":"skill_todaysorders","inputs":{"day":"today"}},{"id":"reminder","kind":"iphone","title":"Add a reminder","after":["orders"],"app":"allternit","action":"reminders.create","params":{"title":"Pack {{steps.orders.vars.count}} orders","due":"2026-12-28T10:00:00-06:00"}}],"migratedFrom":null},
{"format":1,"id":"atm_chaseinv01","name":"Chase unpaid invoices","version":3,"enabled":true,"runsOn":"@computer","brain":null,"start":{"kind":"time","schedule":{"type":"cron","expression":"0 8 * * 4","timezone":"America/Chicago"}},"inputs":[],"limits":{"maxRunsPerDay":20,"maxStepsPerRun":100},"steps":[{"id":"find","kind":"app","title":"Find unpaid invoices","after":[],"connectorId":"stripe","tool":"invoices.list","args":{"status":"open"}},{"id":"drafts","kind":"draft","title":"Write the reminders","after":["find"],"for":"text","to":"{{item.phone}}","body":"Hi {{item.name}}, invoice {{item.number}} for {{item.amount}} is due. Can you pay it this week?","forEach":"{{steps.find.output.invoices}}"},{"id":"say_yes","kind":"ask","title":"You say yes","after":["drafts"],"covers":["send"],"sendBackTo":"drafts","ifNoAnswer":"wait","stopAfterHours":72},{"id":"send","kind":"text","title":"Text each customer","after":["say_yes"],"from":"bot_number","botId":"preview-bot-writer","to":"{{item.to}}","body":"{{item.text}}","forEach":"{{steps.drafts.items}}"},{"id":"replies","kind":"wait","title":"Wait for a reply","after":["send"],"event":{"type":"reply","ofStep":"send"},"timeoutMinutes":1440},{"id":"say_call","kind":"ask","title":"You say yes","after":["replies"],"covers":["call"],"ifNoAnswer":"stop","stopAfterHours":24},{"id":"call","kind":"call","title":"Call who did not reply","after":["say_call"],"fromBot":"preview-bot-researcher","to":"{{item.to}}","purpose":"Ask when the open invoice will be paid.","maxMinutes":5,"tries":2,"forEach":"{{steps.replies.unreplied}}"},{"id":"note","kind":"bot","title":"Write up what happened","after":["call"],"botId":"preview-bot-writer","instructions":"Write a short note from these calls: {{steps.call.items}}"}],"migratedFrom":null},
{"format":1,"id":"atm_fixabug01","name":"Fix a bug","version":3,"enabled":true,"runsOn":"@computer","brain":null,"start":{"kind":"event","source":"github","repo":"example-co/storefront","event":"issues.labeled","label":"bug"},"inputs":[],"limits":{"maxRunsPerDay":20,"maxStepsPerRun":100},"steps":[{"id":"repro","kind":"bot","title":"Make it happen again","after":[],"botId":"preview-bot-researcher","instructions":"Read the report and make the bug happen. Report title: {{start.title}}","outputFields":["happened","steps"]},{"id":"happened","kind":"if","title":"Did it happen?","after":["repro"],"decide":"rule","question":"Did it happen?","rule":{"path":"steps.repro.happened","op":"eq","value":"yes"}},{"id":"ask_detail","kind":"ask","title":"You say yes to the question","after":["happened"],"branch":{"of":"happened","is":"no"},"covers":["more_detail"],"ifNoAnswer":"stop","stopAfterHours":72},{"id":"more_detail","kind":"app","title":"Ask for more detail","after":["ask_detail"],"connectorId":"github","tool":"issues.comment","args":{"repo":"example-co/storefront","number":"{{start.number}}","body":"Which phone and browser did you use?"}},{"id":"fix","kind":"code","title":"Write the fix","after":["happened"],"branch":{"of":"happened","is":"yes"},"botId":"preview-bot-a","instructions":"Fix it on a new branch and add a test that fails without the fix. Steps: {{steps.repro.steps}}","workdir":"storefront","outputFields":["branch","notes"]},{"id":"check","kind":"command","title":"Run the tests","after":["fix"],"command":"npm test -- \"$AREA\"","env":{"AREA":"checkout"},"workdir":"storefront","onFail":{"do":"retry","goTo":"fix","maxTries":3}},{"id":"review","kind":"ask","title":"You say yes","after":["check"],"covers":["open_pr"],"sendBackTo":"fix","ifNoAnswer":"wait","stopAfterHours":72},{"id":"open_pr","kind":"app","title":"Send the fix for merge","after":["review"],"connectorId":"github","tool":"pulls.create","args":{"repo":"example-co/storefront","head":"{{steps.fix.branch}}","title":"Fix: pay button","body":"{{steps.fix.notes}}"}}],"migratedFrom":null},
{"format":1,"id":"atm_summary01","name":"Morning summary","version":1,"enabled":true,"runsOn":"@computer","brain":"allternit/glm-5.3","start":{"kind":"time","schedule":{"type":"cron","expression":"0 9 * * 1-5","timezone":"@zone"}},"inputs":[],"limits":{"maxRunsPerDay":50,"maxStepsPerRun":100},"steps":[{"id":"sum","kind":"bot","title":"Sum up what changed since yesterday","after":[],"botId":"preview-bot-writer","instructions":"Sum up what changed since yesterday"}]},
{"format":1,"id":"atm_site0001","name":"Check my whole site","version":1,"enabled":true,"runsOn":"@computer","brain":null,"start":{"kind":"time","schedule":{"type":"cron","expression":"0 10 * * 1","timezone":"@zone"}},"inputs":[],"limits":{"maxRunsPerDay":50,"maxStepsPerRun":100},"steps":[{"id":"run","kind":"command","title":"Open every page","after":[],"command":"npm run check"},{"id":"tell","kind":"bot","title":"Write up what broke","after":["run"],"botId":"preview-bot-researcher","instructions":"Write up what broke"}]},
{"format":1,"id":"atm_urgent01","name":"Watch for urgent email","version":1,"enabled":true,"runsOn":"@computer","brain":null,"start":{"kind":"time","schedule":{"type":"cron","expression":"*/30 8-18 * * *","timezone":"@zone"}},"inputs":[],"limits":{"maxRunsPerDay":50,"maxStepsPerRun":100},"steps":[{"id":"read","kind":"app","title":"Read new email","after":[],"connectorId":"gmail","tool":"messages.list","args":{}}]},
{"format":1,"id":"atm_calls001","name":"Write up my calls","version":1,"enabled":true,"runsOn":"@computer","brain":null,"start":{"kind":"event","source":"allternit","event":"call.ended"},"inputs":[],"limits":{"maxRunsPerDay":50,"maxStepsPerRun":100},"steps":[{"id":"w","kind":"bot","title":"Write the call up","after":[],"botId":"preview-bot-writer","instructions":"Write the call up"}]},
{"format":1,"id":"atm_news0001","name":"Weekly newsletter","version":1,"enabled":true,"runsOn":"@computer","brain":null,"start":{"kind":"time","schedule":{"type":"cron","expression":"0 11 * * 5","timezone":"@zone"}},"inputs":[],"limits":{"maxRunsPerDay":50,"maxStepsPerRun":100},"steps":[{"id":"w","kind":"bot","title":"Write the draft","after":[],"botId":"preview-bot-writer","instructions":"Write the draft"},{"id":"yes","kind":"ask","title":"You say yes","after":["w"],"covers":["send"],"ifNoAnswer":"wait","stopAfterHours":72},{"id":"send","kind":"app","title":"Send it","after":["yes"],"connectorId":"gmail","tool":"messages.send","args":{}}]},
{"format":1,"id":"atm_payout01","name":"Payout report","version":1,"enabled":true,"runsOn":"@computer","brain":null,"start":{"kind":"time","schedule":{"type":"cron","expression":"0 8 * * 4","timezone":"@zone"}},"inputs":[],"limits":{"maxRunsPerDay":50,"maxStepsPerRun":100},"steps":[{"id":"p","kind":"app","title":"Read the payouts","after":[],"connectorId":"stripe","tool":"payouts.list","args":{}}]},
{"format":1,"id":"atm_fact0001","name":"Check a fact","version":1,"enabled":false,"runsOn":"@computer","brain":null,"start":{"kind":"ask","phrase":"Check a fact"},"inputs":[],"limits":{"maxRunsPerDay":50,"maxStepsPerRun":100},"steps":[{"id":"c","kind":"bot","title":"Check it with two sources","after":[],"botId":"preview-bot-researcher","instructions":"Check it with two sources"}]}
]
"""#

    private static let runsJSON = #"""
[
{"id":"run_running01","automationId":"atm_morning001","automationName":"Morning on my iPhone","definitionVersion":3,"state":"running","test":false,"start":{"kind":"ask"},"runsOn":"@computer","createdAt":"@-20","startedAt":"@-20","endedAt":null,"definition":{"format":1,"id":"atm_morning001","name":"Morning on my iPhone","version":3,"enabled":true,"runsOn":"@computer","brain":null,"start":{"kind":"ask","phrase":"Start my morning"},"inputs":[],"limits":{"maxRunsPerDay":20,"maxStepsPerRun":100},"steps":[{"id":"sum","kind":"bot","title":"Sum up my day","after":[],"botId":"preview-bot-writer","instructions":"Meetings, weather and what needs me, in five lines.","outputFields":["ordersToPack"]},{"id":"orders","kind":"replay","title":"Check today's orders","after":["sum"],"source":"teach","skillId":"skill_todaysorders","inputs":{"day":"today"}},{"id":"reminder","kind":"iphone","title":"Add a reminder","after":["orders"],"app":"allternit","action":"reminders.create","params":{"title":"Pack {{steps.orders.vars.count}} orders","due":"2026-12-28T10:00:00-06:00"}}],"migratedFrom":null},"inputs":{},"steps":[{"stepId":"sum","state":"done","tries":1,"startedAt":null,"endedAt":null,"result":{"text":"Two meetings. 7 orders to pack.","ordersToPack":"7"},"error":null},{"stepId":"orders","state":"running","tries":1,"startedAt":null,"endedAt":null,"result":null,"error":null},{"stepId":"reminder","state":"pending","tries":0,"startedAt":null,"endedAt":null,"result":null,"error":null}]},
{"id":"run_waiting01","automationId":"atm_chaseinv01","automationName":"Chase unpaid invoices","definitionVersion":3,"state":"waiting","test":false,"start":{"kind":"time"},"runsOn":"@computer","createdAt":"@-20","startedAt":"@-20","endedAt":null,"waiting":{"reason":"event","stepId":"replies","until":"@1420","message":"Waiting for a reply."},"definition":{"format":1,"id":"atm_chaseinv01","name":"Chase unpaid invoices","version":3,"enabled":true,"runsOn":"@computer","brain":null,"start":{"kind":"time","schedule":{"type":"cron","expression":"0 8 * * 4","timezone":"America/Chicago"}},"inputs":[],"limits":{"maxRunsPerDay":20,"maxStepsPerRun":100},"steps":[{"id":"find","kind":"app","title":"Find unpaid invoices","after":[],"connectorId":"stripe","tool":"invoices.list","args":{"status":"open"}},{"id":"drafts","kind":"draft","title":"Write the reminders","after":["find"],"for":"text","to":"{{item.phone}}","body":"Hi {{item.name}}, invoice {{item.number}} for {{item.amount}} is due. Can you pay it this week?","forEach":"{{steps.find.output.invoices}}"},{"id":"say_yes","kind":"ask","title":"You say yes","after":["drafts"],"covers":["send"],"sendBackTo":"drafts","ifNoAnswer":"wait","stopAfterHours":72},{"id":"send","kind":"text","title":"Text each customer","after":["say_yes"],"from":"bot_number","botId":"preview-bot-writer","to":"{{item.to}}","body":"{{item.text}}","forEach":"{{steps.drafts.items}}"},{"id":"replies","kind":"wait","title":"Wait for a reply","after":["send"],"event":{"type":"reply","ofStep":"send"},"timeoutMinutes":1440},{"id":"say_call","kind":"ask","title":"You say yes","after":["replies"],"covers":["call"],"ifNoAnswer":"stop","stopAfterHours":24},{"id":"call","kind":"call","title":"Call who did not reply","after":["say_call"],"fromBot":"preview-bot-researcher","to":"{{item.to}}","purpose":"Ask when the open invoice will be paid.","maxMinutes":5,"tries":2,"forEach":"{{steps.replies.unreplied}}"},{"id":"note","kind":"bot","title":"Write up what happened","after":["call"],"botId":"preview-bot-writer","instructions":"Write a short note from these calls: {{steps.call.items}}"}],"migratedFrom":null},"inputs":{},"steps":[{"stepId":"find","state":"done","tries":1,"startedAt":null,"endedAt":null,"result":{},"error":null},{"stepId":"drafts","state":"done","tries":1,"startedAt":null,"endedAt":null,"result":{},"error":null},{"stepId":"say_yes","state":"done","tries":1,"startedAt":null,"endedAt":null,"result":{"answer":"approved"},"error":null},{"stepId":"send","state":"done","tries":1,"startedAt":null,"endedAt":null,"result":{"items":[]},"error":null},{"stepId":"replies","state":"waiting","tries":1,"startedAt":null,"endedAt":null,"result":null,"error":null},{"stepId":"say_call","state":"pending","tries":0,"startedAt":null,"endedAt":null,"result":null,"error":null},{"stepId":"call","state":"pending","tries":0,"startedAt":null,"endedAt":null,"result":null,"error":null},{"stepId":"note","state":"pending","tries":0,"startedAt":null,"endedAt":null,"result":null,"error":null}]},
{"id":"run_needsyou01","automationId":"atm_fixabug01","automationName":"Fix a bug","definitionVersion":3,"state":"needs_you","test":false,"start":{"kind":"event","source":"github"},"runsOn":"@computer","createdAt":"@-20","startedAt":"@-20","endedAt":null,"needsYou":{"reason":"approval","stepId":"review","approvalId":"apv_openpr0001","message":"Waiting for your yes."},"definition":{"format":1,"id":"atm_fixabug01","name":"Fix a bug","version":3,"enabled":true,"runsOn":"@computer","brain":null,"start":{"kind":"event","source":"github","repo":"example-co/storefront","event":"issues.labeled","label":"bug"},"inputs":[],"limits":{"maxRunsPerDay":20,"maxStepsPerRun":100},"steps":[{"id":"repro","kind":"bot","title":"Make it happen again","after":[],"botId":"preview-bot-researcher","instructions":"Read the report and make the bug happen. Report title: {{start.title}}","outputFields":["happened","steps"]},{"id":"happened","kind":"if","title":"Did it happen?","after":["repro"],"decide":"rule","question":"Did it happen?","rule":{"path":"steps.repro.happened","op":"eq","value":"yes"}},{"id":"ask_detail","kind":"ask","title":"You say yes to the question","after":["happened"],"branch":{"of":"happened","is":"no"},"covers":["more_detail"],"ifNoAnswer":"stop","stopAfterHours":72},{"id":"more_detail","kind":"app","title":"Ask for more detail","after":["ask_detail"],"connectorId":"github","tool":"issues.comment","args":{"repo":"example-co/storefront","number":"{{start.number}}","body":"Which phone and browser did you use?"}},{"id":"fix","kind":"code","title":"Write the fix","after":["happened"],"branch":{"of":"happened","is":"yes"},"botId":"preview-bot-a","instructions":"Fix it on a new branch and add a test that fails without the fix. Steps: {{steps.repro.steps}}","workdir":"storefront","outputFields":["branch","notes"]},{"id":"check","kind":"command","title":"Run the tests","after":["fix"],"command":"npm test -- \"$AREA\"","env":{"AREA":"checkout"},"workdir":"storefront","onFail":{"do":"retry","goTo":"fix","maxTries":3}},{"id":"review","kind":"ask","title":"You say yes","after":["check"],"covers":["open_pr"],"sendBackTo":"fix","ifNoAnswer":"wait","stopAfterHours":72},{"id":"open_pr","kind":"app","title":"Send the fix for merge","after":["review"],"connectorId":"github","tool":"pulls.create","args":{"repo":"example-co/storefront","head":"{{steps.fix.branch}}","title":"Fix: pay button","body":"{{steps.fix.notes}}"}}],"migratedFrom":null},"inputs":{},"steps":[{"stepId":"repro","state":"done","tries":1,"startedAt":null,"endedAt":null,"result":{"happened":"yes","steps":"Open checkout on a phone and tap Pay."},"error":null},{"stepId":"happened","state":"done","tries":1,"startedAt":null,"endedAt":null,"result":{"answer":"yes"},"error":null},{"stepId":"ask_detail","state":"skipped","tries":0,"startedAt":null,"endedAt":null,"result":null,"error":null},{"stepId":"more_detail","state":"skipped","tries":0,"startedAt":null,"endedAt":null,"result":null,"error":null},{"stepId":"fix","state":"done","tries":2,"startedAt":null,"endedAt":null,"result":{"branch":"fix/pay-button","notes":"Pay now fires on phones."},"error":null},{"stepId":"check","state":"done","tries":2,"startedAt":null,"endedAt":null,"result":{"stdout":"12 passed","exitCode":0},"error":null},{"stepId":"review","state":"needs_you","tries":1,"startedAt":null,"endedAt":null,"result":null,"error":null},{"stepId":"open_pr","state":"pending","tries":0,"startedAt":null,"endedAt":null,"result":null,"error":null}]},
{"id":"run_done00001","automationId":"atm_morning001","automationName":"Morning on my iPhone","definitionVersion":3,"state":"done","test":false,"start":{"kind":"ask"},"runsOn":"@computer","createdAt":"@-1460","startedAt":"@-1460","endedAt":"@-1460","definition":{"format":1,"id":"atm_morning001","name":"Morning on my iPhone","version":3,"enabled":true,"runsOn":"@computer","brain":null,"start":{"kind":"ask","phrase":"Start my morning"},"inputs":[],"limits":{"maxRunsPerDay":20,"maxStepsPerRun":100},"steps":[{"id":"sum","kind":"bot","title":"Sum up my day","after":[],"botId":"preview-bot-writer","instructions":"Meetings, weather and what needs me, in five lines.","outputFields":["ordersToPack"]},{"id":"orders","kind":"replay","title":"Check today's orders","after":["sum"],"source":"teach","skillId":"skill_todaysorders","inputs":{"day":"today"}},{"id":"reminder","kind":"iphone","title":"Add a reminder","after":["orders"],"app":"allternit","action":"reminders.create","params":{"title":"Pack {{steps.orders.vars.count}} orders","due":"2026-12-28T10:00:00-06:00"}}],"migratedFrom":null},"inputs":{},"steps":[{"stepId":"sum","state":"done","tries":1,"startedAt":null,"endedAt":null,"result":{"text":"Two meetings. 7 orders to pack.","ordersToPack":"7"},"error":null},{"stepId":"orders","state":"done","tries":1,"startedAt":null,"endedAt":null,"result":{"vars":{"count":"7"},"log":[{"index":0,"action":"Open the shop","ok":true}],"receiptHash":"sha256:c6f7773c170e0ae3cc3b163ca700242e7cbcfbb12b6aec64e6d6e4d506eda560"},"error":null},{"stepId":"reminder","state":"done","tries":1,"startedAt":null,"endedAt":null,"result":{"output":"Added"},"error":null}]},
{"id":"run_failed001","automationId":"atm_chaseinv01","automationName":"Chase unpaid invoices","definitionVersion":3,"state":"failed","test":false,"start":{"kind":"time"},"runsOn":"@computer","createdAt":"@-4320","startedAt":"@-4320","endedAt":"@-4320","error":{"code":"sms_not_active","message":"This number isn't registered for US texts yet."},"definition":{"format":1,"id":"atm_chaseinv01","name":"Chase unpaid invoices","version":3,"enabled":true,"runsOn":"@computer","brain":null,"start":{"kind":"time","schedule":{"type":"cron","expression":"0 8 * * 4","timezone":"America/Chicago"}},"inputs":[],"limits":{"maxRunsPerDay":20,"maxStepsPerRun":100},"steps":[{"id":"find","kind":"app","title":"Find unpaid invoices","after":[],"connectorId":"stripe","tool":"invoices.list","args":{"status":"open"}},{"id":"drafts","kind":"draft","title":"Write the reminders","after":["find"],"for":"text","to":"{{item.phone}}","body":"Hi {{item.name}}, invoice {{item.number}} for {{item.amount}} is due. Can you pay it this week?","forEach":"{{steps.find.output.invoices}}"},{"id":"say_yes","kind":"ask","title":"You say yes","after":["drafts"],"covers":["send"],"sendBackTo":"drafts","ifNoAnswer":"wait","stopAfterHours":72},{"id":"send","kind":"text","title":"Text each customer","after":["say_yes"],"from":"bot_number","botId":"preview-bot-writer","to":"{{item.to}}","body":"{{item.text}}","forEach":"{{steps.drafts.items}}"},{"id":"replies","kind":"wait","title":"Wait for a reply","after":["send"],"event":{"type":"reply","ofStep":"send"},"timeoutMinutes":1440},{"id":"say_call","kind":"ask","title":"You say yes","after":["replies"],"covers":["call"],"ifNoAnswer":"stop","stopAfterHours":24},{"id":"call","kind":"call","title":"Call who did not reply","after":["say_call"],"fromBot":"preview-bot-researcher","to":"{{item.to}}","purpose":"Ask when the open invoice will be paid.","maxMinutes":5,"tries":2,"forEach":"{{steps.replies.unreplied}}"},{"id":"note","kind":"bot","title":"Write up what happened","after":["call"],"botId":"preview-bot-writer","instructions":"Write a short note from these calls: {{steps.call.items}}"}],"migratedFrom":null},"inputs":{},"steps":[{"stepId":"find","state":"done","tries":1,"startedAt":null,"endedAt":null,"result":{},"error":null},{"stepId":"drafts","state":"done","tries":1,"startedAt":null,"endedAt":null,"result":{},"error":null},{"stepId":"say_yes","state":"done","tries":1,"startedAt":null,"endedAt":null,"result":{"answer":"approved"},"error":null},{"stepId":"send","state":"failed","tries":1,"startedAt":null,"endedAt":null,"result":null,"error":{"code":"sms_not_active","message":"This number isn't registered for US texts yet."}},{"stepId":"replies","state":"pending","tries":0,"startedAt":null,"endedAt":null,"result":null,"error":null},{"stepId":"say_call","state":"pending","tries":0,"startedAt":null,"endedAt":null,"result":null,"error":null},{"stepId":"call","state":"pending","tries":0,"startedAt":null,"endedAt":null,"result":null,"error":null},{"stepId":"note","state":"pending","tries":0,"startedAt":null,"endedAt":null,"result":null,"error":null}]},
{"id":"run_unknown001","automationId":"atm_chaseinv01","automationName":"Chase unpaid invoices","definitionVersion":3,"state":"needs_you","test":false,"start":{"kind":"time"},"runsOn":"@computer","createdAt":"@-2880","startedAt":"@-2880","endedAt":null,"needsYou":{"reason":"result_unknown","stepId":"call","message":"Did the call go through?"},"definition":{"format":1,"id":"atm_chaseinv01","name":"Chase unpaid invoices","version":3,"enabled":true,"runsOn":"@computer","brain":null,"start":{"kind":"time","schedule":{"type":"cron","expression":"0 8 * * 4","timezone":"America/Chicago"}},"inputs":[],"limits":{"maxRunsPerDay":20,"maxStepsPerRun":100},"steps":[{"id":"find","kind":"app","title":"Find unpaid invoices","after":[],"connectorId":"stripe","tool":"invoices.list","args":{"status":"open"}},{"id":"drafts","kind":"draft","title":"Write the reminders","after":["find"],"for":"text","to":"{{item.phone}}","body":"Hi {{item.name}}, invoice {{item.number}} for {{item.amount}} is due. Can you pay it this week?","forEach":"{{steps.find.output.invoices}}"},{"id":"say_yes","kind":"ask","title":"You say yes","after":["drafts"],"covers":["send"],"sendBackTo":"drafts","ifNoAnswer":"wait","stopAfterHours":72},{"id":"send","kind":"text","title":"Text each customer","after":["say_yes"],"from":"bot_number","botId":"preview-bot-writer","to":"{{item.to}}","body":"{{item.text}}","forEach":"{{steps.drafts.items}}"},{"id":"replies","kind":"wait","title":"Wait for a reply","after":["send"],"event":{"type":"reply","ofStep":"send"},"timeoutMinutes":1440},{"id":"say_call","kind":"ask","title":"You say yes","after":["replies"],"covers":["call"],"ifNoAnswer":"stop","stopAfterHours":24},{"id":"call","kind":"call","title":"Call who did not reply","after":["say_call"],"fromBot":"preview-bot-researcher","to":"{{item.to}}","purpose":"Ask when the open invoice will be paid.","maxMinutes":5,"tries":2,"forEach":"{{steps.replies.unreplied}}"},{"id":"note","kind":"bot","title":"Write up what happened","after":["call"],"botId":"preview-bot-writer","instructions":"Write a short note from these calls: {{steps.call.items}}"}],"migratedFrom":null},"inputs":{},"steps":[{"stepId":"find","state":"done","tries":1,"startedAt":null,"endedAt":null,"result":{},"error":null},{"stepId":"drafts","state":"done","tries":1,"startedAt":null,"endedAt":null,"result":{},"error":null},{"stepId":"say_yes","state":"done","tries":1,"startedAt":null,"endedAt":null,"result":{"answer":"approved"},"error":null},{"stepId":"send","state":"done","tries":1,"startedAt":null,"endedAt":null,"result":{},"error":null},{"stepId":"replies","state":"done","tries":1,"startedAt":null,"endedAt":null,"result":{"replied":false,"timedOut":true,"replies":[],"unreplied":[{"to":"+16125550142"}]},"error":null},{"stepId":"say_call","state":"done","tries":1,"startedAt":null,"endedAt":null,"result":{"answer":"approved"},"error":null},{"stepId":"call","state":"result_unknown","tries":1,"startedAt":null,"endedAt":null,"result":null,"error":{"code":"result_unknown","message":"We lost contact, so we can't tell if it happened. Check before doing it again."}},{"stepId":"note","state":"pending","tries":0,"startedAt":null,"endedAt":null,"result":null,"error":null}]}
]
"""#
}
#endif
