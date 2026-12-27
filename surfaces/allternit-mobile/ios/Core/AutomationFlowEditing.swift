import Foundation

// The task editor's own edits: a definition stays the JSON it came as, so a
// field or a step this build doesn't know is saved back unchanged.

extension FlowDefinition {
    init(fields: [String: JSONValue]) { self.fields = fields }

    static func blank(runsOn: String?) -> FlowDefinition {
        FlowDefinition(fields: [
            "format": .number(1), "name": .string(""), "enabled": .bool(true),
            "runsOn": runsOn.map(JSONValue.string) ?? .null, "brain": .null,
            "start": .object(["kind": .string("ask")]), "inputs": .array([]),
            "limits": .object(["maxRunsPerDay": .number(20), "maxStepsPerRun": .number(100)]), "steps": .array([]),
        ])
    }

    func step(_ id: String) -> FlowStep? { steps.first { $0.id == id } }

    mutating func put(_ steps: [FlowStep]) { fields["steps"] = .array(steps.map { .object($0.fields) }) }

    mutating func edit(step id: String, _ change: (inout [String: JSONValue]) -> Void) {
        put(steps.map { step in
            guard step.id == id else { return step }
            var next = step.fields
            change(&next)
            return FlowStep(fields: next)
        })
    }

    /// Everything that has to end before this step.
    func ancestors(of id: String) -> Set<String> {
        let map = Dictionary(steps.map { ($0.id, $0) }, uniquingKeysWith: { $1 })
        var found: Set<String> = []
        var open = map[id]?.after ?? []
        while let next = open.popLast() {
            if found.insert(next).inserted { open += map[next]?.after ?? [] }
        }
        return found
    }

    // MARK: Adding

    private func newId(_ kind: String, _ taken: Set<String>) -> String {
        // Never an id this task had before: results are kept under it.
        while true {
            let id = "\(kind)_\(String(UInt32.random(in: 0x1000...0xFFFFF), radix: 36))"
            if !taken.contains(id) { return id }
        }
    }

    /// Puts a new step after `from` (nil: first). What came next follows the new
    /// one. After a check, `branch` picks its path. A text or call brings its
    /// "You say yes" step in the same edit. Returns the new step's id.
    mutating func insert(_ kind: String, after from: String?, branch: String? = nil) -> String {
        var all = steps
        let id = newId(kind, Set(all.map(\.id)))
        var added = [FlowStep.blank(kind, id: id)]
        var head = id
        if FlowStep.sends(kind) {
            head = newId("ask", Set(all.map(\.id)))
            var ask = FlowStep.blank("ask", id: head).fields
            ask["covers"] = .array([.string(id)])
            added[0] = FlowStep(fields: added[0].fields.merging(["after": .array([.string(head)])]) { $1 })
            added.insert(FlowStep(fields: ask), at: 0)
        }
        let side = branch.flatMap { b in from.map { ($0, b) } }
        var first = added[0].fields
        first["after"] = .array(from.map { [.string($0)] } ?? [])
        if let side { first["branch"] = .object(["of": .string(side.0), "is": .string(side.1)]) }
        added[0] = FlowStep(fields: first)

        all = all.map { step in
            var next = step.fields
            if let from {
                guard step.after.contains(from) else { return step }
                if let side {
                    guard step.branch?.of == side.0, step.branch?.is == side.1 else { return step }
                }
                next["after"] = .array(step.after.map { .string($0 == from ? id : $0) })
                if step.branch?.of == from { next["branch"] = nil }
            } else {
                guard step.after.isEmpty else { return step }
                next["after"] = .array([.string(id)])
            }
            // After a new check, what came next is its "yes".
            if kind == "if", next["branch"] == nil { next["branch"] = .object(["of": .string(id), "is": .string("yes")]) }
            return FlowStep(fields: next)
        }
        let at = from.flatMap { f in all.firstIndex { $0.id == f } }.map { $0 + 1 } ?? 0
        all.insert(contentsOf: added, at: at)
        put(all)
        return id
    }

    /// Two new steps at the same time, joined by a "Wait for all" that what
    /// came next now follows. Returns the first one's id.
    mutating func insertSideBySide(after from: String?, branch: String? = nil) -> String {
        let join = insert("all", after: from, branch: branch)
        guard let made = step(join) else { return join }
        var taken = Set(steps.map(\.id))
        let pair = (0..<2).map { _ -> FlowStep in
            let id = newId("bot", taken)
            taken.insert(id)
            var fields = FlowStep.blank("bot", id: id).fields
            fields["after"] = made.fields["after"]
            fields["branch"] = made.fields["branch"]
            return FlowStep(fields: fields)
        }
        edit(step: join) {
            $0["after"] = .array(pair.map { .string($0.id) })
            $0["branch"] = nil
        }
        var all = steps
        all.insert(contentsOf: pair, at: all.firstIndex { $0.id == join } ?? all.endIndex)
        put(all)
        return pair[0].id
    }

    /// One more step at the same time as `id`. What followed `id` now waits for both.
    mutating func addBeside(_ id: String) -> String {
        guard let old = step(id) else { return id }
        let new = newId("bot", Set(steps.map(\.id)))
        var fields = FlowStep.blank("bot", id: new).fields
        fields["after"] = .array(old.after.map(JSONValue.string))
        fields["branch"] = old.fields["branch"]
        put(steps.flatMap { step -> [FlowStep] in
            if step.id == id { return [step, FlowStep(fields: fields)] }
            guard step.after.contains(id), step.branch?.of != id else { return [step] }
            return [FlowStep(fields: step.fields.merging(["after": .array((step.after + [new]).map(JSONValue.string))]) { $1 })]
        })
        return new
    }

    /// Whether another step starts at the same moment as this one.
    func hasCompany(_ id: String) -> Bool {
        func place(_ step: FlowStep) -> String {
            // A text or call starts where its "You say yes" does.
            let first = steps.first { $0.kind == "ask" && $0.covers.contains(step.id) } ?? step
            return first.after.sorted().joined(separator: " ") + "|" + (first.branch.map { "\($0.of) \($0.is)" } ?? "")
        }
        guard let step = step(id), step.kind != "ask" else { return false }
        let mine = place(step)
        return steps.contains { $0.id != id && $0.kind != "ask" && place($0) == mine }
    }

    // MARK: What a bot's step can use

    /// Whether words from outside are filled into this step: what an event start
    /// brought, a result that comes from outside, or one that passes it on. Such
    /// a step can't open web pages. The server's `takes_outside_data` is the same rule.
    func takesOutsideData(_ id: String) -> Bool {
        var seen: Set<String> = []
        return takesOutsideData(id, &seen)
    }

    private func takesOutsideData(_ id: String, _ seen: inout Set<String>) -> Bool {
        seen.insert(id)
        for text in Self.texts(in: .object(step(id)?.fields ?? [:])) {
            for path in Self.references(in: text).map(\.path) {
                let parts = path.split(separator: ".").map(String.init)
                if parts.first == "start", start?.kind == "event" { return true }
                guard parts.count > 1, parts[0] == "steps", let from = step(parts[1]) else { continue }
                switch from.kind {
                case "app", "wait", "iphone", "replay", "command", "call":
                    return true
                case "bot", "code", "plan", "draft":
                    if from.kind != "draft", let reads = from.fields["reads"]?.text {
                        if reads == "apps" { return true }
                    } else if !seen.contains(from.id), takesOutsideData(from.id, &seen) {
                        return true
                    }
                default:
                    continue
                }
            }
        }
        return false
    }

    /// `web` or `apps`: the person's pick, else what the computer will use.
    func reads(_ id: String) -> String {
        step(id)?.fields["reads"]?.text ?? (takesOutsideData(id) ? "apps" : "web")
    }

    static let webIsOff = "This step reads outside data, so it can't open web pages. Do the research in a step before it."

    private static func texts(in value: JSONValue) -> [String] {
        switch value {
        case .string(let text): return [text]
        case .array(let list): return list.flatMap(texts)
        case .object(let fields): return fields.values.flatMap(texts)
        default: return []
        }
    }

    // MARK: Removing

    /// The "You say yes" step of a text or call goes only with it.
    func canRemove(_ id: String) -> Bool {
        guard let step = step(id) else { return false }
        return step.kind != "ask" || !step.covers.contains { self.step($0).map { FlowStep.sends($0.kind) } ?? false }
    }

    /// Takes a step out. A check takes its "no" path along when it has a "yes"
    /// one, or those steps would run every time. Returns what else went.
    mutating func remove(_ id: String) -> [String] {
        guard canRemove(id), let step = step(id) else { return [] }
        var also: Set<String> = []
        if step.kind == "if", steps.contains(where: { $0.branch?.of == id && $0.branch?.is == "yes" }) {
            also = Set(steps.filter { $0.branch?.of == id && $0.branch?.is == "no" }.map(\.id))
            var grew = true
            while grew {
                grew = false
                for next in steps where !also.contains(next.id) && !next.after.isEmpty && next.after.allSatisfy(also.contains) {
                    also.insert(next.id)
                    grew = true
                }
            }
        }
        let titles = steps.filter { also.contains($0.id) && $0.kind != "ask" }.map(\.title)
        // Texts and calls first, so their "You say yes" steps can go.
        for gone in steps.filter({ also.contains($0.id) }).sorted(by: { $0.kind != "ask" && $1.kind == "ask" }) { takeOut(gone.id) }
        takeOut(id)
        return titles
    }

    private mutating func takeOut(_ id: String) {
        var emptied: [String] = []
        for ask in steps where ask.kind == "ask" && ask.covers.contains(id) {
            let left = ask.covers.filter { $0 != id }
            edit(step: ask.id) { $0["covers"] = .array(left.map(JSONValue.string)) }
            if left.isEmpty { emptied.append(ask.id) }
        }
        for gone in emptied + [id] { drop(gone) }
    }

    private mutating func drop(_ id: String) {
        guard let gone = step(id) else { return }
        put(steps.filter { $0.id != id }.map { step in
            var next = step.fields
            if step.branch?.of == id { next["branch"] = nil }
            if step.after.contains(id) {
                var after: [String] = []
                for p in step.after.flatMap({ $0 == id ? gone.after : [$0] }) where !after.contains(p) { after.append(p) }
                next["after"] = .array(after.map(JSONValue.string))
                if next["branch"] == nil, let of = gone.branch?.of, after.contains(of) { next["branch"] = gone.fields["branch"] }
            }
            if next["onFail"]?.fields?["goTo"]?.text == id { next["onFail"] = nil }
            if next["sendBackTo"]?.text == id { next["sendBackTo"] = nil }
            return FlowStep(fields: next)
        })
    }

    // MARK: Checking

    /// What can be seen from here. The server checks everything on save.
    func problems() -> [FlowProblem] {
        var out: [FlowProblem] = []
        let title = name.trimmingCharacters(in: .whitespacesAndNewlines)
        if title.isEmpty || title.count > 80 { out.append(.init(stepId: nil, field: "name", message: "Give it a name of up to 80 characters.")) }
        if steps.isEmpty { out.append(.init(stepId: nil, field: "steps", message: "Add a step first.")) }
        if let start, start.kind == "event", start.source == "app", (start.connectorId ?? "").isEmpty || (start.event ?? "").isEmpty {
            out.append(.init(stepId: nil, field: "start", message: "Pick an app and what happens in it."))
        }
        for step in steps {
            func missing(_ field: String, _ words: String = "Fill this in.") { out.append(.init(stepId: step.id, field: field, message: words)) }
            for field in FlowStep.required[step.kind] ?? [] where step.fields[field]?.text?.isEmpty ?? true { missing(field) }
            switch step.kind {
            case "text":
                let to = step.fields["to"]?.text ?? step.fields["to"]?.list?.compactMap(\.text).first
                if (to ?? "").isEmpty, (step.fields["chatId"]?.text ?? "").isEmpty { missing("to", "Pick who gets it.") }
                if step.fields["from"]?.text == "bot_number", (step.botId ?? "").isEmpty { missing("botId", "Pick the bot whose number sends it.") }
            case "iphone":
                if (step.fields["action"]?.text ?? "").isEmpty, (step.fields["shortcut"]?.text ?? "").isEmpty { missing("action", "Pick an action.") }
            case "command":
                if step.fields["command"]?.text?.contains("{{") == true { missing("command", "Pass results in as values, not inside the command.") }
            case "bot", "code", "plan":
                if step.fields["reads"]?.text == "web", takesOutsideData(step.id) { missing("reads", Self.webIsOff) }
            default: break
            }
        }
        return out
    }

    // MARK: Results of earlier steps

    /// What this step may use: results of the steps before it, and before its "You say yes".
    func results(for id: String) -> [(ref: String, words: String)] {
        let ask = steps.first { $0.kind == "ask" && $0.covers.contains(id) }
        let before = ancestors(of: ask?.id ?? id)
        var out: [(String, String)] = []
        if step(id)?.fields["forEach"] != nil { out += ["item.to", "item.name", "item.text"].map { ($0, words(for: $0)) } }
        for step in steps where before.contains(step.id) {
            let keys = (FlowStep.results[step.kind] ?? []).map(\.0) + (step.fields["outputFields"]?.list ?? []).compactMap(\.text)
            out += keys.map { "steps.\(step.id).\($0)" }.map { ($0, words(for: $0)) }
        }
        if start?.kind == "event" { out.append(("start", words(for: "start"))) }
        out += (fields["inputs"]?.list ?? []).compactMap { $0.fields?["name"]?.text }.map { "inputs.\($0)" }.map { ($0, words(for: $0)) }
        return out
    }

    /// `steps.find.output` as "Find invoices: result".
    private func words(for path: String) -> String {
        let parts = path.split(separator: ".").map(String.init)
        let rest = parts.dropFirst().joined(separator: " ")
        switch parts.first {
        case "item": return rest.isEmpty ? "each one" : "each one's \(rest)"
        case "start": return rest.isEmpty ? "what started it" : "start: \(rest)"
        case "inputs": return rest == "text" ? "what you said" : "input: \(rest)"
        case "steps":
            guard parts.count > 1, let at = steps.firstIndex(where: { $0.id == parts[1] }) else { return path }
            let step = steps[at]
            let title = step.title.filter { !"[]{}".contains($0) }
            let same = steps[..<at].filter { $0.title == step.title }.count
            let key = parts.count > 2 ? parts[2] : ""
            let known = FlowStep.results[step.kind]?.first { $0.0 == key }?.1 ?? key
            return "\(title)\(same > 0 ? " \(same + 1)" : ""): \(([known] + parts.dropFirst(3)).joined(separator: " "))"
        default: return path
        }
    }

    /// `{{…}}` as `[words]`, or as it is when that couldn't be turned back.
    func readable(_ text: String, for id: String) -> String {
        guard text.contains("{{") else { return text }
        var out = text
        for ref in Self.references(in: text) { out = out.replacingOccurrences(of: ref.whole, with: "[\(words(for: ref.path))]") }
        return stored(out, for: id, before: text) == text ? out : text
    }

    /// The words back to references: only names this step can use, or already used.
    func stored(_ typed: String, for id: String, before: String) -> String {
        guard typed.contains("[") else { return typed }
        var out = typed
        for path in Self.references(in: before).map(\.path) + results(for: id).map(\.ref) {
            out = out.replacingOccurrences(of: "[\(words(for: path))]", with: "{{\(path)}}")
        }
        return out
    }

    private static func references(in text: String) -> [(whole: String, path: String)] {
        guard let regex = try? NSRegularExpression(pattern: #"\{\{\s*([^{}]*?)\s*\}\}"#) else { return [] }
        let all = text as NSString
        return regex.matches(in: text, range: NSRange(location: 0, length: all.length))
            .map { (all.substring(with: $0.range), all.substring(with: $0.range(at: 1))) }
    }
}

extension FlowStep {
    var after: [String] { (fields["after"]?.list ?? []).compactMap(\.text) }
    var covers: [String] { (fields["covers"]?.list ?? []).compactMap(\.text) }
    var branch: (of: String, is: String)? {
        guard let value = fields["branch"]?.fields, let of = value["of"]?.text, let side = value["is"]?.text else { return nil }
        return (of, side)
    }

    static func sends(_ kind: String) -> Bool { kind == "text" || kind == "call" }

    static let names: [(kind: String, name: String, icon: String)] = [
        ("bot", "A bot", "cpu"), ("code", "Change code", "chevron.left.forwardslash.chevron.right"), ("app", "An app", "square.grid.2x2"),
        ("command", "A command", "terminal"), ("plan", "Gizzi plans it", "list.bullet.clipboard"), ("iphone", "iPhone action", "iphone"),
        ("replay", "Replay a recording", "record.circle"), ("draft", "Write a draft", "square.and.pencil"), ("text", "Text someone", "message"),
        ("call", "Call someone", "phone"), ("ask", "Ask me first", "hand.raised"), ("if", "If / else", "arrow.triangle.branch"),
        ("all", "Wait for all", "arrow.triangle.merge"), ("wait", "Wait", "clock"),
    ]

    static let required: [String: [String]] = [
        "bot": ["botId", "instructions"], "code": ["botId", "instructions"], "app": ["connectorId", "tool"], "command": ["command"],
        "if": ["question"], "text": ["body"], "draft": ["to", "body"], "call": ["fromBot", "to", "purpose"], "replay": ["skillId"], "plan": ["goal"],
    ]

    static let results: [String: [(String, String)]] = [
        "bot": [("text", "answer")], "code": [("text", "answer")], "app": [("output", "result")],
        "command": [("stdout", "output"), ("exitCode", "exit code")], "if": [("answer", "yes or no")],
        "wait": [("replies", "replies"), ("unreplied", "who did not reply"), ("replied", "anyone replied")],
        "ask": [("note", "your note")], "text": [("items", "who got it")], "draft": [("text", "draft"), ("items", "all drafts")],
        "call": [("summary", "summary"), ("outcome", "how it went")], "iphone": [("output", "result")],
        "replay": [("vars", "what it found")], "plan": [("result", "result")],
    ]

    static func blank(_ kind: String, id: String) -> FlowStep {
        let title = kind == "ask" ? "You say yes" : names.first { $0.kind == kind }?.name ?? kind
        var fields: [String: JSONValue] = ["id": .string(id), "kind": .string(kind), "title": .string(title), "after": .array([])]
        let more: [String: JSONValue]
        switch kind {
        case "bot", "code": more = ["botId": .string(""), "instructions": .string("")]
        case "app": more = ["connectorId": .string(""), "tool": .string(""), "args": .object([:])]
        case "command": more = ["command": .string("")]
        case "if": more = ["decide": .string("me"), "question": .string("")]
        case "all": more = ["pass": .string("all")]
        case "wait": more = ["forSeconds": .number(3600)]
        case "ask": more = ["covers": .array([]), "ifNoAnswer": .string("wait"), "stopAfterHours": .number(72)]
        case "text": more = ["from": .string("bot_number"), "botId": .string(""), "to": .string(""), "body": .string("")]
        case "draft": more = ["for": .string("text"), "to": .string(""), "body": .string("")]
        case "call": more = ["fromBot": .string(""), "to": .string(""), "purpose": .string(""), "maxMinutes": .number(5), "tries": .number(1)]
        case "iphone": more = ["app": .string("allternit"), "action": .string("")]
        case "replay": more = ["source": .string("teach"), "skillId": .string("")]
        case "plan": more = ["goal": .string("")]
        default: more = [:]
        }
        fields.merge(more) { $1 }
        return FlowStep(fields: fields)
    }
}
